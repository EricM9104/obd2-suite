//! Session glue: transport + ELM327 + parameter definitions + traffic log.
//! Used by `obd-cli` today and the FFI/app layer later.

use crate::elm327::{
    DataResponse, Elm, ElmError, ElmOptions, InitReport, RawResponse, TrafficSink,
};
use crate::j1979;
use crate::log::TrafficWriter;
use crate::params::{ParamDef, Params};
use crate::transport::Transport;
use std::io::Write;
use std::sync::{Arc, Mutex};
use thiserror::Error;

type SharedLog = Arc<Mutex<TrafficWriter<Box<dyn Write + Send>>>>;

fn make_sink(log: &SharedLog) -> TrafficSink {
    let log = Arc::clone(log);
    Box::new(move |dir: &str, text: &str| {
        if let Ok(mut w) = log.lock() {
            let _ = w.record(dir, text);
        }
    })
}

#[derive(Debug, Error)]
pub enum SessionError {
    #[error(transparent)]
    Elm(#[from] ElmError),
    #[error(transparent)]
    Params(#[from] crate::params::ParamsError),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone)]
pub struct ParamValue {
    pub id: String,
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub raw: Vec<u8>,
}

pub struct Session {
    pub elm: Elm,
    pub params: Params,
    pub transport_desc: String,
    pub adapter: Option<String>,
    pub protocol_desc: Option<String>,
    pub battery_volts: Option<f64>,
    pub init_transcript: Vec<String>,
    log: Option<SharedLog>,
}

/// Build the wire request for a parameter definition.
/// Mode 22 includes GM's mandatory trailing `01` data-rate byte (PLAN §10 S1:
/// community-corroborated; confirm on vehicle in Phase 2).
pub fn request_text_for(def: &ParamDef) -> String {
    match def.mode {
        0x01 => format!("01{:02X}", def.pid),
        0x22 => format!("22{:04X}01", def.pid),
        m => format!("{m:02X}{:04X}", def.pid),
    }
}

impl Session {
    /// Open a session: wraps the transport in an ELM327 client and runs init.
    /// Pass `log` to capture all traffic from the first byte (recommended).
    pub fn open(
        transport: Box<dyn Transport>,
        opts: ElmOptions,
        params: Params,
        log: Option<Box<dyn Write + Send>>,
    ) -> Result<Self, SessionError> {
        let transport_desc = transport.describe();
        let mut elm = Elm::new(transport, opts);
        let log = log.map(|w| {
            let shared: SharedLog = Arc::new(Mutex::new(TrafficWriter::new(w)));
            elm.set_sink(Some(make_sink(&shared)));
            shared
        });
        let report: InitReport = elm.init()?;
        Ok(Self {
            elm,
            params,
            transport_desc,
            adapter: report.adapter,
            protocol_desc: report.protocol_desc,
            battery_volts: report.battery_volts,
            init_transcript: report.transcript,
            log,
        })
    }

    /// Attach (or replace) the traffic log; captures every exchange onward.
    pub fn set_log(&mut self, w: Box<dyn Write + Send>) {
        let shared: SharedLog = Arc::new(Mutex::new(TrafficWriter::new(w)));
        self.elm.set_sink(Some(make_sink(&shared)));
        self.log = Some(shared);
    }

    pub fn logging(&self) -> bool {
        self.log.is_some()
    }

    pub fn log_note(&mut self, text: &str) {
        if let Some(l) = &self.log {
            if let Ok(mut w) = l.lock() {
                let _ = w.record("note", text);
            }
        }
    }

    /// Send an arbitrary command line (traffic logged by the ELM sink).
    pub fn command(&mut self, cmd: &str) -> Result<RawResponse, ElmError> {
        self.elm.command(cmd)
    }

    /// Send a data request (traffic logged by the ELM sink).
    pub fn request(&mut self, req: &str) -> Result<DataResponse, ElmError> {
        self.elm.request(req)
    }

    /// Request and decode one parameter; validates the response mode/PID echo.
    pub fn request_param(&mut self, def: &ParamDef) -> Result<ParamValue, SessionError> {
        let req = request_text_for(def);
        let resp = self.request(&req)?;
        let flat: Vec<u8> = resp.data_lines.iter().flatten().copied().collect();
        let expected: Vec<u8> = match def.mode {
            0x01 => vec![0x41, (def.pid & 0xFF) as u8],
            0x22 => vec![0x62, (def.pid >> 8) as u8, (def.pid & 0xFF) as u8],
            m => {
                return Err(SessionError::Other(format!(
                    "mode {m:#x} not supported yet"
                )))
            }
        };
        if flat.len() < expected.len() || flat[..expected.len()] != expected[..] {
            return Err(SessionError::Elm(ElmError::Garbled(format!(
                "response echo mismatch for {}: {:02X?}",
                def.id, flat
            ))));
        }
        let data = &flat[expected.len()..];
        let value = self
            .params
            .decode(def, data)
            .map_err(|e| SessionError::Other(format!("decode {}: {e}", def.id)))?;
        Ok(ParamValue {
            id: def.id.clone(),
            name: def.name.clone(),
            unit: def.unit.clone(),
            value,
            raw: data.to_vec(),
        })
    }

    /// VIN (Mode 09 PID 02, SAE J1979).
    pub fn vin(&mut self) -> Result<String, SessionError> {
        let resp = self.request("0902")?;
        j1979::decode_vin(&resp.data_lines).map_err(SessionError::Other)
    }

    /// DTC list for a mode: 03 stored, 07 pending, 0A permanent (SAE J1979).
    pub fn dtc(&mut self, mode: u8) -> Result<Vec<String>, SessionError> {
        let resp = self.request(&format!("{mode:02X}"))?;
        let flat: Vec<u8> = resp.data_lines.iter().flatten().copied().collect();
        Ok(j1979::decode_dtc_list(&flat))
    }

    /// MIL + DTC count from Mode 01 PID 01 (SAE J1979).
    pub fn mil_status(&mut self) -> Result<(bool, u8), SessionError> {
        let resp = self.request("0101")?;
        let flat: Vec<u8> = resp.data_lines.iter().flatten().copied().collect();
        if flat.len() < 3 || flat[0] != 0x41 || flat[1] != 0x01 {
            return Err(SessionError::Elm(ElmError::Garbled(format!(
                "unexpected 0101 response: {flat:02X?}"
            ))));
        }
        Ok(j1979::mil_and_count(flat[2]))
    }

    /// Mode 04: clear stored DTCs. **Callers must gate this behind explicit
    /// user confirmation** — the CLI enforces a typed confirmation phrase.
    pub fn clear_dtc(&mut self) -> Result<(), SessionError> {
        self.request("04")?;
        Ok(())
    }

    /// Adapter-measured battery voltage (ATRV); updates session state.
    pub fn battery(&mut self) -> Result<f64, ElmError> {
        let v = self.elm.battery()?;
        self.log_note(&format!("ATRV {v:.1}V"));
        self.battery_volts = Some(v);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockTransport;
    use crate::params::Params;
    use std::path::PathBuf;

    fn params_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../params")
    }

    fn scripted_session() -> Session {
        // Init sequence responses (see elm327 tests) then 010C RPM = 0x1BFA.
        let responses = [
            "ATZ\r\rELM327 v1.5\r\r>",
            "ATE0\rOK\r\r>",
            "OK\r\r>", // ATL0
            "OK\r\r>", // ATS1
            "OK\r\r>", // ATH1
            "OK\r\r>", // ATSP2
            "SAE J1850 VPW\r\r>",
            "ELM327 v1.5\r\r>",
            "12.3V\r\r>",
            "48 6B 10 41 0C 1B FA\r\n>",
        ];
        let transport = Box::new(MockTransport::new(&responses));
        let params = Params::load_dir(&params_dir()).expect("params dir loads");
        Session::open(transport, ElmOptions::default(), params, None).unwrap()
    }

    #[test]
    fn request_param_decodes_rpm() {
        let mut s = scripted_session();
        let def = s.params.get(0x01, 0x0C).unwrap().clone();
        let v = s.request_param(&def).unwrap();
        assert_eq!(v.value, 1790.5);
        assert_eq!(v.unit, "rpm");
        assert_eq!(v.raw, vec![0x1B, 0xFA]);
    }

    #[test]
    fn request_text_for_mode22_has_rate_byte() {
        let def = ParamDef {
            id: "t".into(),
            name: "t".into(),
            mode: 0x22,
            pid: 0x1940,
            bytes: 1,
            formula: "A".into(),
            unit: String::new(),
            source: "x".into(),
            verified: crate::params::Verified::No,
            min: None,
            max: None,
            note: None,
        };
        assert_eq!(request_text_for(&def), "22194001");
    }
}
