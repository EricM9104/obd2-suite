//! obd-sim — an ELM327 adapter + synthetic J1850 VPW vehicle.
//!
//! Message-level emulation: realistic ELM AT behavior (echo, headers, spaces,
//! protocol selection, BUS INIT / NO DATA / UNABLE TO CONNECT) with scripted,
//! time-varying PID values, DTC lists and fault injection. Bit-level bus
//! fidelity belongs to Phase 3 hardware work (bench rig first).

pub mod engine;
pub mod scenario;
pub mod server;

pub use engine::{Engine, Outcome};
pub use scenario::{Compiled, Faults, Scenario};
pub use server::{serve_connection, serve_tcp};
