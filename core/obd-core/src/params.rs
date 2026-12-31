//! User-editable parameter definitions (TOML).
//!
//! PROJECT RULE (docs/PLAN.md §1): never invent PIDs, addresses or keys.
//! The loader **refuses** any entry whose `source` is missing or literally
//! "unverified". Community-sourced entries should carry `verified = false`
//! until confirmed against the vehicle; standard (SAE J1979) entries are
//! `verified = true` with the standard cited.

use crate::formula::{Formula, FormulaError};
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verified {
    /// Standard / legislated definition, source is the standard itself.
    Yes,
    /// Community or documented source, not yet confirmed on this vehicle.
    No,
    /// An entry without an explicit verification status is unverified.
    #[default]
    Unverified,
}

impl fmt::Display for Verified {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Verified::Yes => write!(f, "verified"),
            Verified::No => write!(f, "unconfirmed"),
            Verified::Unverified => write!(f, "UNVERIFIED"),
        }
    }
}

impl<'de> Deserialize<'de> for Verified {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = Verified;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "true, false or \"unverified\"")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Verified, E> {
                Ok(if v { Verified::Yes } else { Verified::No })
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Verified, E> {
                match v.to_ascii_lowercase().as_str() {
                    "unverified" => Ok(Verified::Unverified),
                    "false" => Ok(Verified::No),
                    "true" => Ok(Verified::Yes),
                    other => Err(E::custom(format!("bad verified value {other:?}"))),
                }
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ParamDef {
    pub id: String,
    pub name: String,
    /// Request service mode, e.g. 0x01 (J1979 current data), 0x22 (GM enhanced).
    pub mode: u8,
    /// PID; 8-bit for mode 01, 16-bit for mode 22.
    pub pid: u16,
    /// Payload size in bytes. Required so the poller knows the width.
    pub bytes: usize,
    pub formula: String,
    #[serde(default)]
    pub unit: String,
    /// Citation. Required by the loader — see module docs.
    /// (Serde default is empty so the validator reports the project rule,
    /// not a raw serde "missing field" error.)
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub verified: Verified,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub note: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ParamsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{file}: parse error: {msg}")]
    Parse { file: String, msg: String },
    #[error("{file}: parameter '{id}': {msg}")]
    Validation {
        file: String,
        id: String,
        msg: String,
    },
    #[error("{file}: duplicate id '{id}'")]
    DuplicateId { file: String, id: String },
    #[error("{file}: duplicate (mode,pid) 0x{mode:02X}/0x{pid:04X}")]
    DuplicateKey { file: String, mode: u8, pid: u16 },
}

/// File wrapper: TOML documents are maps, entries live in `[[parameter]]`.
#[derive(Debug, Deserialize)]
struct ParamFile {
    #[serde(default)]
    parameter: Vec<ParamDef>,
}

#[derive(Debug, Clone)]
pub struct Params {
    defs: Vec<ParamDef>,
    compiled: HashMap<(u8, u16), Formula>,
    by_id: HashMap<String, usize>,
    by_key: HashMap<(u8, u16), usize>,
}

impl Params {
    /// Load and validate every `*.toml` file in `dir` (sorted by filename).
    pub fn load_dir(dir: &Path) -> Result<Self, ParamsError> {
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .collect();
        files.sort();
        if files.is_empty() {
            return Err(ParamsError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no .toml parameter files found in {}", dir.display()),
            )));
        }
        let mut params = Params {
            defs: Vec::new(),
            compiled: HashMap::new(),
            by_id: HashMap::new(),
            by_key: HashMap::new(),
        };
        for file in files {
            let fname = file.display().to_string();
            let text = std::fs::read_to_string(&file)?;
            // TOML has no top-level arrays: entries live in `[[parameter]]`.
            let defs: Vec<ParamDef> = toml::from_str::<ParamFile>(&text)
                .map_err(|e| ParamsError::Parse {
                    file: fname.clone(),
                    msg: e.to_string(),
                })?
                .parameter;
            for def in defs {
                validate_def(&fname, &def)?;
                let key = (def.mode, def.pid);
                if params.by_id.contains_key(&def.id) {
                    return Err(ParamsError::DuplicateId {
                        file: fname,
                        id: def.id,
                    });
                }
                if params.by_key.contains_key(&key) {
                    return Err(ParamsError::DuplicateKey {
                        file: fname,
                        mode: key.0,
                        pid: key.1,
                    });
                }
                let formula =
                    Formula::parse(&def.formula).map_err(|e| ParamsError::Validation {
                        file: fname.clone(),
                        id: def.id.clone(),
                        msg: format!("formula: {e}"),
                    })?;
                params.compiled.insert(key, formula);
                params.by_id.insert(def.id.clone(), params.defs.len());
                params.by_key.insert(key, params.defs.len());
                params.defs.push(def);
            }
        }
        Ok(params)
    }

    pub fn defs(&self) -> &[ParamDef] {
        &self.defs
    }

    pub fn get(&self, mode: u8, pid: u16) -> Option<&ParamDef> {
        self.by_key.get(&(mode, pid)).map(|&i| &self.defs[i])
    }

    pub fn get_by_id(&self, id: &str) -> Option<&ParamDef> {
        self.by_id.get(id).map(|&i| &self.defs[i])
    }

    pub fn defs_for_mode(&self, mode: u8) -> Vec<&ParamDef> {
        self.defs.iter().filter(|d| d.mode == mode).collect()
    }

    /// Decode payload bytes (after mode+PID) into a physical value.
    pub fn decode(&self, def: &ParamDef, data: &[u8]) -> Result<f64, FormulaError> {
        let formula = self
            .compiled
            .get(&(def.mode, def.pid))
            .expect("formula compiled at load");
        let names: [&str; 8] = ["A", "B", "C", "D", "E", "F", "G", "H"];
        formula.eval(&|name: &str| {
            if let Some(i) = names.iter().position(|n| *n == name) {
                data.get(i).map(|&b| b as f64)
            } else if name == "t" {
                Some(0.0)
            } else {
                None
            }
        })
    }
}

fn validate_def(file: &str, def: &ParamDef) -> Result<(), ParamsError> {
    let v = |msg: String| -> ParamsError {
        ParamsError::Validation {
            file: file.to_string(),
            id: def.id.clone(),
            msg,
        }
    };
    if def.id.trim().is_empty() {
        return Err(v("id must not be empty".into()));
    }
    let src = def.source.trim();
    if src.is_empty() || src.eq_ignore_ascii_case("unverified") {
        // Project rule: cite a source or the entry does not load.
        return Err(v(
            "missing source citation — every parameter must cite a source \
             (project rule: never invent PIDs, addresses or keys)"
                .into(),
        ));
    }
    if !(1..=17).contains(&def.bytes) {
        return Err(v(format!("bytes must be 1..=17, got {}", def.bytes)));
    }
    if !matches!(def.mode, 0x01 | 0x09 | 0x22) {
        return Err(v(format!(
            "mode 0x{:02X} not supported yet (0x01 J1979, 0x09 vehicle info; 0x22 GM arrives in Phase 2)",
            def.mode
        )));
    }
    if def.mode == 0x01 && def.pid > 0xFF {
        return Err(v("mode 01 PIDs are 8-bit".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp(files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        for (name, content) in files {
            std::fs::write(path.join(name), content).unwrap();
        }
        // Leak the dir so tests using the returned path keep it alive.
        std::mem::forget(dir);
        path
    }

    #[test]
    fn loads_valid_entry() {
        let dir = write_temp(&[(
            "p.toml",
            r#"
[[parameter]]
id = "m01_0c_rpm"
name = "Engine RPM"
mode = 0x01
pid = 0x0C
bytes = 2
formula = "(A*256 + B) / 4"
unit = "rpm"
source = "SAE J1979 (Mode 01 PID table)"
verified = true
"#,
        )]);
        let p = Params::load_dir(&dir).unwrap();
        let def = p.get(0x01, 0x0C).unwrap();
        assert_eq!(p.decode(def, &[0x1B, 0xFA]).unwrap(), 1790.5);
        assert_eq!(def.verified, Verified::Yes);
    }

    #[test]
    fn rejects_missing_source() {
        let dir = write_temp(&[(
            "p.toml",
            r#"
[[parameter]]
id = "made_up"
name = "Made Up"
mode = 0x01
pid = 0xEE
bytes = 1
formula = "A"
unit = "?"
verified = false
"#,
        )]);
        let err = Params::load_dir(&dir).unwrap_err().to_string();
        assert!(err.contains("missing source citation"), "{err}");
    }

    #[test]
    fn rejects_unverified_source_word() {
        let dir = write_temp(&[(
            "p.toml",
            r#"
[[parameter]]
id = "made_up2"
name = "Made Up"
mode = 0x01
pid = 0xEE
bytes = 1
formula = "A"
unit = "?"
source = "unverified"
verified = "unverified"
"#,
        )]);
        assert!(Params::load_dir(&dir).is_err());
    }

    #[test]
    fn accepts_marked_unverified_with_citation() {
        let dir = write_temp(&[(
            "p.toml",
            r#"
[[parameter]]
id = "gm_example"
name = "Example"
mode = 0x22
pid = 0x1940
bytes = 1
formula = "A - 40"
unit = "C"
source = "community doc (citation string)"
verified = "unverified"
"#,
        )]);
        let p = Params::load_dir(&dir).unwrap();
        let def = p.get(0x22, 0x1940).unwrap();
        assert_eq!(def.verified, Verified::Unverified);
        assert_eq!(p.decode(def, &[90]).unwrap(), 50.0);
    }

    #[test]
    fn rejects_duplicate_key() {
        let dir = write_temp(&[(
            "p.toml",
            r#"
[[parameter]]
id = "a"
name = "A"
mode = 0x01
pid = 0x0C
bytes = 2
formula = "A"
source = "x"
verified = true

[[parameter]]
id = "b"
name = "B"
mode = 0x01
pid = 0x0C
bytes = 2
formula = "B"
source = "x"
verified = true
"#,
        )]);
        assert!(matches!(
            Params::load_dir(&dir),
            Err(ParamsError::DuplicateKey { .. })
        ));
    }
}
