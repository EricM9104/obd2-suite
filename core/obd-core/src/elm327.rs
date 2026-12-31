//! ELM327 AT command client.
//!
//! Command set and protocol numbers cited to the ELM Electronics ELM327
//! datasheet (freely distributed, e.g. ELM327DS.pdf): protocol 2 = SAE J1850
//! VPW (10.4 kbaud), ATRV = adapter battery voltage, ATH1 = show header
//! bytes, ATSPn = set protocol, etc.
//!
//! We keep headers ON by default so the traffic log captures the complete
//! wire picture (GM VPW responses carry a 3-byte header, e.g. `48 6B 10`
//! for legislated replies); the decoder strips them.

use crate::transport::{is_timeout, Transport};
use std::io;
use std::time::{Duration, Instant};
use thiserror::Error;

pub const PROMPT: char = '>';

/// Optional traffic sink wired into every exchange (tx + rx lines).
/// `Session` uses this so the traffic log captures init from the first byte.
pub type TrafficSink = Box<dyn FnMut(&str, &str) + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Auto,
    Vpw,
}

impl Protocol {
    pub fn atsp_arg(self) -> &'static str {
        match self {
            Protocol::Auto => "0",
            // ELM327 datasheet: protocol 2 = SAE J1850 VPW (10.4 kbaud)
            Protocol::Vpw => "2",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ElmOptions {
    pub protocol: Protocol,
    /// ATH1 — keep header bytes in responses (traffic log completeness).
    pub headers: bool,
    /// ATS1 — spaces between hex bytes.
    pub spaces: bool,
    /// Per-read transport timeout while waiting for response chunks.
    pub chunk_timeout: Duration,
    /// Maximum wall time to wait for the prompt per command.
    pub total_timeout: Duration,
}

impl Default for ElmOptions {
    fn default() -> Self {
        Self {
            protocol: Protocol::Vpw,
            headers: true,
            spaces: true,
            chunk_timeout: Duration::from_millis(250),
            total_timeout: Duration::from_secs(6),
        }
    }
}

#[derive(Debug, Error)]
pub enum ElmError {
    #[error("I/O: {0}")]
    Io(#[from] io::Error),
    #[error("timeout waiting for adapter prompt")]
    Timeout,
    #[error("adapter closed the connection")]
    Eof,
    #[error("no data from vehicle")]
    NoData,
    #[error("unable to connect to vehicle")]
    UnableToConnect,
    #[error("bus init failed")]
    BusInitFailed,
    #[error("response stopped (vehicle stopped responding)")]
    Stopped,
    #[error("CAN error")]
    CanError,
    #[error("format error (FB)")]
    FbError,
    #[error("adapter error: {0}")]
    Adapter(String),
    #[error("garbled response: {0:?}")]
    Garbled(String),
}

#[derive(Debug, Clone)]
pub struct RawResponse {
    pub raw: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DataResponse {
    pub raw: String,
    /// Cleaned text lines as the adapter produced them.
    pub raw_lines: Vec<String>,
    /// Payload bytes per response line, with the VPW rx header stripped when
    /// headers were on (e.g. `48 6B 10 41 0C 1B FA` -> `41 0C 1B FA`).
    pub data_lines: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct InitReport {
    pub adapter: Option<String>,
    pub protocol_desc: Option<String>,
    pub battery_volts: Option<f64>,
    pub transcript: Vec<String>,
}

pub struct Elm {
    t: Box<dyn Transport>,
    opts: ElmOptions,
    sink: Option<TrafficSink>,
}

pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// Remove echo lines / prompt artifacts, drop empties.
fn clean_lines(raw: &str, cmd_norm: &str) -> Vec<String> {
    raw.split(['\r', '\n'])
        .map(|l| l.trim().trim_end_matches(PROMPT).trim())
        .filter(|l| !l.is_empty())
        .filter(|l| normalize(l) != cmd_norm)
        .map(|l| l.to_string())
        .collect()
}

/// Parse one hex data line into bytes, optionally stripping the VPW rx header.
pub fn parse_data_line(line: &str, headers: bool) -> Result<Vec<u8>, ElmError> {
    let mut s = line.trim();
    // ISO-TP style line numbering ("0:", "1:") used on some protocols.
    if let Some(pos) = s.find(':') {
        let head = &s[..pos];
        if !head.is_empty() && head.len() <= 2 && head.chars().all(|c| c.is_ascii_digit()) {
            s = s[pos + 1..].trim();
        }
    }
    if s.is_empty() {
        return Err(ElmError::Garbled(line.to_string()));
    }
    let mut bytes = Vec::new();
    for tok in s.split_whitespace() {
        if tok.len() != 2 || !tok.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ElmError::Garbled(line.to_string()));
        }
        let b = u8::from_str_radix(tok, 16).map_err(|_| ElmError::Garbled(line.to_string()))?;
        bytes.push(b);
    }
    if headers {
        // J1850 VPW responses carry a 3-byte rx header (e.g. 48 6B 10).
        if bytes.len() < 4 {
            return Err(ElmError::Garbled(line.to_string()));
        }
        bytes.drain(0..3);
    }
    Ok(bytes)
}

fn parse_battery(line: &str) -> Option<f64> {
    let s = line.trim().trim_end_matches(['V', 'v']).trim();
    s.parse::<f64>().ok()
}

impl Elm {
    pub fn new(mut transport: Box<dyn Transport>, opts: ElmOptions) -> Self {
        let _ = transport.set_read_timeout(opts.chunk_timeout);
        Self {
            t: transport,
            opts,
            sink: None,
        }
    }

    /// Wire a traffic sink (called by `Session` before init).
    pub fn set_sink(&mut self, sink: Option<TrafficSink>) {
        self.sink = sink;
    }

    pub fn has_sink(&self) -> bool {
        self.sink.is_some()
    }

    pub fn options(&self) -> &ElmOptions {
        &self.opts
    }

    /// Access the underlying transport (tests, tooling).
    pub fn transport_mut(&mut self) -> &mut Box<dyn Transport> {
        &mut self.t
    }

    fn read_until_prompt(&mut self) -> Result<String, ElmError> {
        let start = Instant::now();
        let mut buf: Vec<u8> = Vec::with_capacity(256);
        let mut chunk = [0u8; 512];
        loop {
            match self.t.read_some(&mut chunk) {
                Ok(0) => return Err(ElmError::Eof),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(ref e) if is_timeout(e) => {}
                Err(e) => return Err(ElmError::Io(e)),
            }
            if buf.contains(&(PROMPT as u8)) {
                break;
            }
            if start.elapsed() >= self.opts.total_timeout {
                return Err(ElmError::Timeout);
            }
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    fn exchange(&mut self, cmd: &str) -> Result<RawResponse, ElmError> {
        if let Some(sink) = &mut self.sink {
            sink("tx", cmd);
        }
        self.t.write_all(format!("{cmd}\r").as_bytes())?;
        let raw = self.read_until_prompt()?;
        let cmd_norm = normalize(cmd);
        let lines = clean_lines(&raw, &cmd_norm);
        if let Some(sink) = &mut self.sink {
            for line in &lines {
                sink("rx", line);
            }
        }
        Ok(RawResponse { raw, lines })
    }

    /// Send an arbitrary command line (raw terminal path); returns cleaned lines.
    pub fn command(&mut self, cmd: &str) -> Result<RawResponse, ElmError> {
        self.exchange(cmd)
    }

    fn check_status_lines(&self, lines: &[String]) -> Result<(), ElmError> {
        for line in lines {
            let up = normalize(line);
            if up == "?" || up == "ERROR" {
                return Err(ElmError::Adapter(line.clone()));
            }
        }
        Ok(())
    }

    /// Data request (e.g. `010C`). Fails on error statuses; informational
    /// lines (`SEARCHING...`, `BUS INIT...OK`) are skipped.
    pub fn request(&mut self, req: &str) -> Result<DataResponse, ElmError> {
        let resp = self.exchange(req)?;
        let mut data_lines = Vec::new();
        for line in &resp.lines {
            let up = normalize(line);
            if up.contains("NODATA") {
                return Err(ElmError::NoData);
            }
            if up.contains("UNABLETOCONNECT") {
                return Err(ElmError::UnableToConnect);
            }
            if up.contains("BUSINIT") {
                if up.contains("FAIL") {
                    return Err(ElmError::BusInitFailed);
                }
                continue; // "BUS INIT...OK" — informational
            }
            if up.contains("SEARCHING") {
                continue;
            }
            if up == "STOPPED" {
                return Err(ElmError::Stopped);
            }
            if up.contains("CANERROR") {
                return Err(ElmError::CanError);
            }
            if up.contains("FBERROR") {
                return Err(ElmError::FbError);
            }
            if up == "ERROR" || up == "?" {
                return Err(ElmError::Adapter(line.clone()));
            }
            data_lines.push(parse_data_line(line, self.opts.headers)?);
        }
        Ok(DataResponse {
            raw: resp.raw,
            raw_lines: resp.lines,
            data_lines,
        })
    }

    /// Adapter-measured vehicle battery voltage (ATRV, ELM327 datasheet).
    pub fn battery(&mut self) -> Result<f64, ElmError> {
        let resp = self.exchange("ATRV")?;
        let last = resp
            .lines
            .last()
            .ok_or_else(|| ElmError::Adapter("empty ATRV response".into()))?;
        parse_battery(last).ok_or_else(|| ElmError::Adapter(format!("unparseable ATRV: {last:?}")))
    }

    /// Bring the adapter up: reset, echo/linefeed/space/header setup, protocol
    /// selection, then probe identity, protocol description and battery.
    pub fn init(&mut self) -> Result<InitReport, ElmError> {
        // ATZ resets the adapter (echo returns to ON; subsequent echo lines
        // are stripped by clean_lines).
        let _ = self.exchange("ATZ")?;

        let mut setup: Vec<String> = vec![
            "ATE0".into(),
            "ATL0".into(),
            if self.opts.spaces {
                "ATS1".into()
            } else {
                "ATS0".into()
            },
            if self.opts.headers {
                "ATH1".into()
            } else {
                "ATH0".into()
            },
            format!("ATSP{}", self.opts.protocol.atsp_arg()),
        ];
        for cmd in &setup {
            let r = self.exchange(cmd)?;
            self.check_status_lines(&r.lines)?;
        }

        let dp = self.exchange("ATDP")?;
        self.check_status_lines(&dp.lines)?;
        let protocol_desc = dp.lines.last().cloned();

        let ati = self.exchange("ATI")?;
        self.check_status_lines(&ati.lines)?;
        let adapter = ati.lines.last().cloned();

        let battery_volts = self.battery().ok();

        setup.extend(dp.lines.iter().cloned());
        setup.extend(ati.lines.iter().cloned());
        Ok(InitReport {
            adapter,
            protocol_desc,
            battery_volts,
            transcript: setup,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockTransport;

    fn scripted(responses: &[&str]) -> Elm {
        Elm::new(
            Box::new(MockTransport::new(responses)),
            ElmOptions::default(),
        )
    }

    #[test]
    fn init_sequence_against_scripted_adapter() {
        // Echo ON at reset: the adapter echoes each command until ATE0.
        let mut elm = scripted(&[
            "ATZ\r\rELM327 v1.5\r\r>", // ATZ (echo + id)
            "ATE0\rOK\r\r>",           // ATE0 (echo of ATE0 then OK)
            "OK\r\r>",                 // ATL0
            "OK\r\r>",                 // ATS1
            "OK\r\r>",                 // ATH1
            "OK\r\r>",                 // ATSP2
            "SAE J1850 VPW\r\r>",      // ATDP (no OK)
            "ELM327 v1.5\r\r>",        // ATI
            "12.3V\r\r>",              // ATRV
        ]);
        let report = elm.init().unwrap();
        assert_eq!(report.adapter.as_deref(), Some("ELM327 v1.5"));
        assert_eq!(report.protocol_desc.as_deref(), Some("SAE J1850 VPW"));
        assert_eq!(report.battery_volts, Some(12.3));
        let sent: Vec<_> = elm
            .transport_mut()
            .as_any()
            .downcast_ref::<MockTransport>()
            .unwrap()
            .sent()
            .to_vec();
        assert_eq!(sent[0], "ATZ");
        assert!(sent.contains(&"ATSP2".to_string()));
    }

    #[test]
    fn request_strips_vpw_header_and_informational_lines() {
        let mut elm = scripted(&["BUS INIT...OK\r\n48 6B 10 41 0C 1B FA\r\n>"]);
        let resp = elm.request("010C").unwrap();
        assert_eq!(resp.data_lines, vec![vec![0x41, 0x0C, 0x1B, 0xFA]]);
    }

    #[test]
    fn request_no_data() {
        let mut elm = scripted(&["NO DATA\r\n>"]);
        assert!(matches!(elm.request("010C"), Err(ElmError::NoData)));
    }

    #[test]
    fn request_bus_init_failed() {
        let mut elm = scripted(&["BUS INIT...FAILED\r\n>"]);
        assert!(matches!(elm.request("0100"), Err(ElmError::BusInitFailed)));
    }

    #[test]
    fn garbled_line_is_reported() {
        let mut elm = scripted(&["48 6B 10 41 0C ZZ FA\r\n>"]);
        assert!(matches!(elm.request("010C"), Err(ElmError::Garbled(_))));
    }

    #[test]
    fn isotp_numbered_lines() {
        // ISO-TP style numbering is a non-VPW (CAN/ISO-K) behavior; headers off.
        let mut elm = Elm::new(
            Box::new(MockTransport::new(&["0: 41 00 BE 3F\r1: B8 13\r>"])),
            ElmOptions {
                headers: false,
                ..Default::default()
            },
        );
        let resp = elm.request("0100").unwrap();
        assert_eq!(resp.data_lines.len(), 2);
        assert_eq!(resp.data_lines[0], vec![0x41, 0x00, 0xBE, 0x3F]);
    }

    #[test]
    fn eof_is_detected() {
        let mut elm = scripted(&["partial response without prompt"]);
        assert!(matches!(elm.request("0100"), Err(ElmError::Eof)));
    }
}
