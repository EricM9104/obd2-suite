//! Per-connection adapter/vehicle state machine.

use crate::scenario::{Compiled, Scenario};
use obd_core::j1979::dtc_to_bytes;
use std::time::{Duration, Instant};

pub enum Outcome {
    /// Lines to send (each already ending in CRLF; may be empty -> prompt only).
    Text(String),
}

pub struct Engine {
    sc: Scenario,
    comp: Compiled,
    pub echo: bool,
    pub headers: bool,
    pub spaces: bool,
    pub protocol: u8,
    requests: usize,
    garble_counter: usize,
    start: Instant,
    bus_failed_reported: bool,
    hangup: bool,
}

const RX_HEADER: [u8; 3] = [0x48, 0x6B, 0x10]; // GM VPW response header (legislated replies)

impl Engine {
    pub fn new(sc: Scenario, start: Instant) -> Result<Self, String> {
        let comp = sc.compile()?;
        Ok(Self {
            sc,
            comp,
            echo: true,     // ELM327 defaults after ATZ
            headers: false, // ATH0 default
            spaces: true,   // ATS1 default
            protocol: 0,    // auto
            requests: 0,
            garble_counter: 0,
            start,
            bus_failed_reported: false,
            hangup: false,
        })
    }

    pub fn hangup_requested(&self) -> bool {
        self.hangup
    }

    fn secs(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn battery_now(&self) -> f64 {
        self.sc.battery_volts + self.sc.battery_drift_volts * (self.secs() / 300.0).sin()
    }

    fn protocol_desc(&self) -> String {
        match self.protocol {
            0 => "AUTO".into(),
            2 => "SAE J1850 VPW".into(), // ELM327 datasheet protocol 2
            n => format!("PROTOCOL {n}"),
        }
    }

    fn push_ok(out: &mut String) {
        out.push_str("OK\r\n");
    }

    fn push_line(out: &mut String, s: &str) {
        out.push_str(s);
        out.push_str("\r\n");
    }

    pub fn handle_line(&mut self, line: &str) -> Outcome {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Outcome::Text(String::new());
        }
        let mut out = String::new();
        if self.echo {
            out.push_str(trimmed);
            out.push_str("\r\n");
        }
        let up = trimmed.to_ascii_uppercase();
        if up.starts_with("AT") {
            self.handle_at(&up, &mut out);
        } else {
            self.handle_data(&up, &mut out);
        }
        Outcome::Text(out)
    }

    fn reset(&mut self) {
        self.echo = true;
        self.headers = false;
        self.spaces = true;
        self.protocol = 0;
    }

    fn handle_at(&mut self, up: &str, out: &mut String) {
        match up {
            "ATZ" => {
                self.reset();
                Self::push_line(out, &self.sc.adapter);
            }
            "ATI" => Self::push_line(out, &self.sc.adapter),
            "ATRV" => Self::push_line(out, &format!("{:.1}V", self.battery_now())),
            "ATDP" => Self::push_line(out, &self.protocol_desc()),
            "ATDPN" => Self::push_line(out, &format!("{}", self.protocol)),
            "ATE0" => {
                self.echo = false;
                Self::push_ok(out);
            }
            "ATE1" => {
                self.echo = true;
                Self::push_ok(out);
            }
            "ATS0" => {
                self.spaces = false;
                Self::push_ok(out);
            }
            "ATS1" => {
                self.spaces = true;
                Self::push_ok(out);
            }
            "ATH0" => {
                self.headers = false;
                Self::push_ok(out);
            }
            "ATH1" => {
                self.headers = true;
                Self::push_ok(out);
            }
            "ATL0" | "ATL1" => Self::push_ok(out),
            "ATSI" => {
                if self.sc.faults.unable_to_connect {
                    Self::push_line(out, "BUS INIT...FAILED");
                } else {
                    Self::push_line(out, "BUS INIT...OK");
                }
            }
            s if s.starts_with("ATSP") => {
                match s[4..].parse::<u8>() {
                    Ok(n) => self.protocol = n,
                    Err(_) => {
                        out.push_str("?\r\n");
                        return;
                    }
                }
                Self::push_ok(out);
            }
            // ST (timeout), AT (adaptive timing), FI and friends: accept.
            s if s.starts_with("ATST") || s.starts_with("ATAT") => Self::push_ok(out),
            // Unknown AT commands: answer OK like most clone firmware does.
            _ => Self::push_ok(out),
        }
    }

    fn handle_data(&mut self, up: &str, out: &mut String) {
        if up.len() < 2 || !up.len().is_multiple_of(2) || !up.chars().all(|c| c.is_ascii_hexdigit())
        {
            out.push_str("?\r\n");
            return;
        }
        self.requests += 1;
        if self.sc.faults.hangup_after_requests > 0
            && self.requests >= self.sc.faults.hangup_after_requests
        {
            self.hangup = true;
        }
        if self.sc.faults.unable_to_connect {
            // Fixed-protocol ELM behavior: first request reports BUS INIT
            // failure, later ones report the connection as unavailable.
            if !self.bus_failed_reported {
                self.bus_failed_reported = true;
                Self::push_line(out, "BUS INIT...FAILED");
            } else {
                Self::push_line(out, "UNABLE TO CONNECT");
            }
            return;
        }
        if self.sc.response_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.sc.response_delay_ms));
        }
        let bytes: Vec<u8> = (0..up.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&up[i..i + 2], 16).unwrap())
            .collect();
        let mode = bytes[0];
        let rest = &bytes[1..];
        match mode {
            obd_core::j1979::MODE_CURRENT => self.mode01(rest, out),
            obd_core::j1979::MODE_STORED_DTC => {
                self.dtc_mode(0x43, self.sc.stored_dtc.clone(), out)
            }
            obd_core::j1979::MODE_CLEAR_DTC => {
                if self.sc.clearable {
                    self.sc.stored_dtc.clear();
                    self.sc.pending_dtc.clear();
                }
                self.emit(&[0x44], out);
            }
            obd_core::j1979::MODE_PENDING_DTC => {
                self.dtc_mode(0x47, self.sc.pending_dtc.clone(), out)
            }
            obd_core::j1979::MODE_PERMANENT_DTC => {
                self.dtc_mode(0x4A, self.sc.permanent_dtc.clone(), out)
            }
            obd_core::j1979::MODE_VEHICLE_INFO => self.mode09(rest, out),
            // Freeze frames and other modes are not simulated yet.
            _ => Self::push_line(out, "NO DATA"),
        }
    }

    fn dtc_mode(&mut self, resp_mode: u8, codes: Vec<String>, out: &mut String) {
        if codes.is_empty() {
            Self::push_line(out, "NO DATA");
            return;
        }
        let mut bytes = vec![resp_mode];
        for code in &codes {
            if let Some((b1, b2)) = dtc_to_bytes(code) {
                bytes.push(b1);
                bytes.push(b2);
            }
        }
        self.emit(&bytes, out);
    }

    fn mode01(&mut self, pids: &[u8], out: &mut String) {
        if pids.is_empty() {
            out.push_str("?\r\n");
            return;
        }
        for &pidb in pids {
            let pid = pidb as u16;
            if self
                .sc
                .faults
                .no_data_pids
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&format!("{pid:02X}")))
            {
                Self::push_line(out, "NO DATA");
                continue;
            }
            match pid {
                0x00 | 0x20 | 0x40 => {
                    let base = match pid {
                        0x00 => 1,
                        0x20 => 33,
                        _ => 65,
                    };
                    let bmp =
                        bitmap_bytes(&self.comp.pids.keys().copied().collect::<Vec<_>>(), base);
                    let mut line = vec![0x41, pidb];
                    line.extend_from_slice(&bmp);
                    self.emit(&line, out);
                }
                // Monitor status (SAE J1979 PID 01): MIL off, DTC count from
                // the scenario's stored list.
                0x01 => {
                    let a = (self.sc.stored_dtc.len() & 0x7F) as u8;
                    self.emit(&[0x41, 0x01, a], out);
                }
                _ => {
                    let value = self.comp.pids.get(&pid).and_then(|f| {
                        f.eval(&|name: &str| {
                            if name == "t" {
                                Some(self.secs())
                            } else {
                                None
                            }
                        })
                        .ok()
                    });
                    match value.and_then(|v| encode_pid(pid, v)) {
                        Some(mut enc) => {
                            let mut line = vec![0x41, pidb];
                            line.append(&mut enc);
                            self.emit(&line, out);
                        }
                        // Defined in scenario but not encodable, or unknown: bus silent.
                        None => Self::push_line(out, "NO DATA"),
                    }
                }
            }
        }
    }

    fn mode09(&mut self, pids: &[u8], out: &mut String) {
        for &pidb in pids {
            match pidb {
                0x00 => {
                    // Mode 09 support bitmap: we support VIN (PID 02) -> bit 6 of A.
                    let line = [0x49, 0x00, 0x40, 0x00, 0x00, 0x00];
                    self.emit(&line, out);
                }
                0x02 => {
                    let mut vin: Vec<u8> = self.sc.vin.bytes().collect();
                    vin.resize(17, b' ');
                    self.emit(&[&[0x49, 0x02, 0x01], &vin[0..5]].concat(), out);
                    self.emit(&[&[0x49, 0x02, 0x02], &vin[5..11]].concat(), out);
                    self.emit(&[&[0x49, 0x02, 0x03], &vin[11..17]].concat(), out);
                }
                _ => Self::push_line(out, "NO DATA"),
            }
        }
    }

    /// Emit one data line, honoring headers/spaces and the garble fault.
    fn emit(&mut self, bytes: &[u8], out: &mut String) {
        self.garble_counter += 1;
        if self.sc.faults.garble_every > 0
            && self
                .garble_counter
                .is_multiple_of(self.sc.faults.garble_every)
        {
            // Non-hex token ("ZZ") exercises the client's garbled-response path.
            Self::push_line(out, "12 ZZ 34");
            return;
        }
        let mut line: Vec<u8> = Vec::with_capacity(bytes.len() + 3);
        if self.headers {
            line.extend_from_slice(&RX_HEADER);
        }
        line.extend_from_slice(bytes);
        Self::push_line(out, &hex_line(&line, self.spaces));
    }
}

/// Supported-PID bitmap (4 bytes) for a 32-PID window starting at `base`.
fn bitmap_bytes(present: &[u16], base: u16) -> [u8; 4] {
    let mut b = [0u8; 4];
    for &p in present {
        if p > base && p <= base + 32 {
            let off = p - base - 1;
            b[(off / 8) as usize] |= 0x80 >> (off % 8);
        }
    }
    b
}

/// Encode a physical value to response bytes; the inverse of the J1979
/// formulas in params/j1979.toml.
pub fn encode_pid(pid: u16, v: f64) -> Option<Vec<u8>> {
    fn one(v: f64) -> u8 {
        v.round().clamp(0.0, 255.0) as u8
    }
    fn two(v: f64) -> Vec<u8> {
        let x = v.round().clamp(0.0, 65535.0) as u16;
        vec![(x >> 8) as u8, (x & 0xFF) as u8]
    }
    Some(match pid {
        0x04 | 0x11 | 0x45 | 0x47 | 0x4C => vec![one(v * 255.0 / 100.0)], // percent
        0x05 | 0x0F | 0x46 | 0x5C => vec![one(v + 40.0)],                 // temperatures
        0x06..=0x09 => vec![one(v * 128.0 / 100.0 + 128.0)],              // fuel trims %
        0x0A => vec![one(v / 3.0)],                                       // fuel pressure kPa
        0x0B | 0x0D | 0x30 | 0x33 => vec![one(v)],                        // single byte raw
        0x0C => two(v * 4.0),                                             // rpm
        0x0E => vec![one(v * 2.0 + 128.0)],                               // timing advance
        0x10 => two(v * 100.0),                                           // MAF
        0x1F | 0x21 | 0x31 | 0x4D => two(v),                              // counters
        0x42 => two(v * 1000.0),                                          // module voltage
        0x43 => two(v * 255.0 / 100.0),                                   // abs load %
        0x44 => two(v * 32768.0),                                         // equiv ratio
        0x5E => two(v * 20.0),                                            // fuel rate
        _ => return None,
    })
}

pub fn hex_line(bytes: &[u8], spaces: bool) -> String {
    let parts: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    if spaces {
        parts.join(" ")
    } else {
        parts.concat()
    }
}
