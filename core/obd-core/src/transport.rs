//! Byte-stream transport abstraction.
//!
//! The whole protocol stack speaks to devices through this trait. Desktop
//! transports (serial, TCP, PTY) are opened here; on Android, streams opened
//! by the Dart/plugin side will be injected behind the same trait so that all
//! protocol logic stays shared and testable.

use std::io;
use std::time::Duration;

pub trait Transport: Send {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()>;
    /// Blocking read with the configured timeout.
    /// `Ok(0)` means end-of-stream. Timeouts surface as `WouldBlock` or
    /// `TimedOut` — callers should use [`is_timeout`].
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn set_read_timeout(&mut self, timeout: Duration) -> io::Result<()>;
    fn describe(&self) -> String;
    /// Downcast hook (tests/tooling), like `Any::as_any`.
    fn as_any(&self) -> &dyn std::any::Any;
}

/// True when an io error represents a read timeout (as opposed to a hard error).
pub fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

pub struct SerialOpen {
    pub path: String,
    pub baud: u32,
    pub timeout: Duration,
}

/// Open a USB/serial device (ELM327 cables, BT-SPP COM ports after OS binding).
pub fn open_serial(o: SerialOpen) -> io::Result<Box<dyn Transport>> {
    let t = crate::serial::SerialTransport::open(&o.path, o.baud, o.timeout)?;
    Ok(Box::new(t))
}

/// Open a TCP connection — used for WiFi adapters and, primarily, `obd-sim`.
pub fn open_tcp(addr: &str, timeout: Duration) -> io::Result<Box<dyn Transport>> {
    let t = crate::tcp::TcpTransport::connect(addr, timeout)?;
    Ok(Box::new(t))
}

/// Open the slave end of a PTY created by `obd-sim --pty` (Unix only).
#[cfg(unix)]
pub fn open_pty(path: &str, timeout: Duration) -> io::Result<Box<dyn Transport>> {
    let t = crate::pty::PtyTransport::open(path, timeout)?;
    Ok(Box::new(t))
}
