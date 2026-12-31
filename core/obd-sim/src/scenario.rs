//! Scenario files (YAML) describing a synthetic vehicle.
//!
//! Values here are SIMULATOR DATA. PID expressions produce physical values;
//! encoding to response bytes uses the inverse of the SAE J1979 formulas
//! shipped in params/j1979.toml. The default VIN is an obviously synthetic
//! 17-character string, never a real vehicle identity.

use obd_core::formula::Formula;
use serde::Deserialize;
use std::collections::BTreeMap;

fn default_adapter() -> String {
    "ELM327 v1.5".into()
}

fn default_vin() -> String {
    "SIMULATEDVEHICLE1".into() // 17 chars, obviously synthetic
}

fn default_battery() -> f64 {
    12.6
}

fn default_delay() -> u64 {
    12
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct Scenario {
    pub name: String,
    #[serde(default = "default_adapter")]
    pub adapter: String,
    #[serde(default = "default_vin")]
    pub vin: String,
    #[serde(default = "default_battery")]
    pub battery_volts: f64,
    /// Amplitude of a slow sinusoid on ATRV (volts), for realism.
    #[serde(default)]
    pub battery_drift_volts: f64,
    #[serde(default = "default_delay")]
    pub response_delay_ms: u64,
    /// PID (hex string, e.g. "0C") -> expression over `t` (seconds), giving
    /// the *physical* value; the simulator encodes it per J1979.
    #[serde(default)]
    pub pids: BTreeMap<String, String>,
    #[serde(default)]
    pub stored_dtc: Vec<String>,
    #[serde(default)]
    pub pending_dtc: Vec<String>,
    #[serde(default)]
    pub permanent_dtc: Vec<String>,
    #[serde(default = "default_true")]
    pub clearable: bool,
    #[serde(default)]
    pub faults: Faults,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Faults {
    /// PIDs (hex) that answer NO DATA.
    #[serde(default)]
    pub no_data_pids: Vec<String>,
    /// Vehicle never connects: first data request -> BUS INIT...FAILED,
    /// afterwards UNABLE TO CONNECT (ELM327 fixed-protocol behavior).
    #[serde(default)]
    pub unable_to_connect: bool,
    /// Close the connection after this many data requests (0 = never).
    #[serde(default)]
    pub hangup_after_requests: usize,
    /// Replace every Nth emitted data line with a garbled one (0 = never).
    #[serde(default)]
    pub garble_every: usize,
}

#[derive(Debug, Clone)]
pub struct Compiled {
    pub pids: BTreeMap<u16, Formula>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            name: "default".into(),
            adapter: default_adapter(),
            vin: default_vin(),
            battery_volts: default_battery(),
            battery_drift_volts: 0.0,
            response_delay_ms: default_delay(),
            pids: BTreeMap::new(),
            stored_dtc: Vec::new(),
            pending_dtc: Vec::new(),
            permanent_dtc: Vec::new(),
            clearable: true,
            faults: Faults::default(),
        }
    }
}

impl Scenario {
    pub fn from_yaml(text: &str) -> Result<Self, serde_yaml::Error> {
        serde_yaml::from_str(text)
    }

    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::from_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Compile PID expressions; errors carry the offending key/expression.
    pub fn compile(&self) -> Result<Compiled, String> {
        let mut pids = BTreeMap::new();
        for (k, expr) in &self.pids {
            let key = k.trim().trim_start_matches("0x");
            let pid = u16::from_str_radix(key, 16)
                .map_err(|_| format!("bad pid key '{k}' (hex expected)"))?;
            let f = Formula::parse(expr).map_err(|e| format!("pid {k}: formula {expr:?}: {e}"))?;
            pids.insert(pid, f);
        }
        Ok(Compiled { pids })
    }
}
