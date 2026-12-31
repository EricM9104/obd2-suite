//! obd-core — transport, protocol, parameter definitions, logging.
//!
//! Layering (see docs/PLAN.md):
//! - `transport`: byte-stream abstraction; desktops open serial/TCP/PTY here,
//!   Android will inject platform-opened streams through the same trait.
//! - `elm327`: ELM327 AT command client (J1850 VPW, ELM protocol 2).
//! - `j1979`: legislated modes 01/03/04/07/09/0A decoders (SAE J1979).
//! - `params`: user-editable TOML parameter definitions. Entries **must**
//!   carry a `source` citation (project rule: never invent PIDs).
//! - `log`: JSONL traffic log; replay consumes the same format.
//! - `session`: glue used by the CLI today and the FFI/app layer later.

pub mod elm327;
pub mod formula;
pub mod j1979;
pub mod log;
pub mod mock;
pub mod params;
pub mod pty;
pub mod serial;
pub mod session;
pub mod tcp;
pub mod transport;

pub use elm327::{Elm, ElmError, ElmOptions, InitReport, Protocol};
pub use params::{ParamDef, Params, Verified};
pub use session::{ParamValue, Session};
pub use transport::{open_serial, open_tcp, SerialOpen, Transport};

/// convenience Result alias
pub type CoreResult<T, E> = Result<T, E>;
