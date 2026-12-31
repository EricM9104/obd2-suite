//! TCP and PTY servers feeding `Engine`.

use crate::engine::{Engine, Outcome};
use crate::scenario::Scenario;
use obd_core::transport::is_timeout;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Accept loop; one thread per connection. Runs until the listener errors.
pub fn serve_tcp(listener: TcpListener, scenario: Scenario) {
    let start = Instant::now();
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let sc = scenario.clone();
        let st = start;
        std::thread::spawn(move || {
            if let Err(e) = serve_connection(stream, sc, st) {
                eprintln!("sim connection error: {e}");
            }
        });
    }
}

pub fn serve_connection(
    mut stream: TcpStream,
    scenario: Scenario,
    start: Instant,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    let mut engine =
        Engine::new(scenario, start).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(ref e) if is_timeout(e) => {}
            Err(e) => return Err(e),
        }
        while let Some(pos) = buf.iter().position(|&b| b == b'\r' || b == b'\n') {
            let line = String::from_utf8_lossy(&buf[..pos]).into_owned();
            buf.drain(..=pos);
            let Outcome::Text(text) = engine.handle_line(&line);
            if !text.is_empty() {
                stream.write_all(text.as_bytes())?;
            }
            stream.write_all(b">")?;
            stream.flush()?;
            if engine.hangup_requested() {
                return Ok(());
            }
        }
    }
}

/// Create a PTY pair and serve the scenario on the master side (Unix only).
/// Returns the slave path for a client (e.g. `obd-cli --pty <path>`).
#[cfg(unix)]
pub fn serve_pty(scenario: Scenario) -> io::Result<std::path::PathBuf> {
    use std::fs::File;
    use std::os::fd::FromRawFd;
    let mut m: i32 = -1;
    let mut s: i32 = -1;
    unsafe {
        if libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut tio: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(m, &mut tio) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::cfmakeraw(&mut tio);
        if libc::tcsetattr(m, libc::TCSANOW, &tio) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let path = resolve_pts_path(m)?;
    let master = unsafe { File::from_raw_fd(m) };
    // Keep the slave fd open for the process lifetime so the master does not
    // see EIO before a client attaches. Deliberate leak of the OwnedFd.
    let slave = unsafe { std::os::fd::OwnedFd::from_raw_fd(s) };
    std::mem::forget(slave);
    std::thread::spawn(move || {
        if let Err(e) = pty_loop(master, scenario) {
            eprintln!("sim pty loop: {e}");
        }
    });
    Ok(path)
}

#[cfg(unix)]
fn resolve_pts_path(fd: i32) -> io::Result<std::path::PathBuf> {
    for probe in [format!("/proc/self/fd/{fd}"), format!("/dev/fd/{fd}")] {
        if let Ok(p) = std::fs::read_link(&probe) {
            return Ok(p);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "cannot resolve pty slave path (no /proc or /dev/fd)",
    ))
}

#[cfg(unix)]
fn pty_loop(mut master: std::fs::File, scenario: Scenario) -> io::Result<()> {
    let engine_start = Instant::now();
    let mut engine = Engine::new(scenario, engine_start)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        let n = master.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        while let Some(pos) = buf.iter().position(|&b| b == b'\r' || b == b'\n') {
            let line = String::from_utf8_lossy(&buf[..pos]).into_owned();
            buf.drain(..=pos);
            let Outcome::Text(text) = engine.handle_line(&line);
            if !text.is_empty() {
                master.write_all(text.as_bytes())?;
            }
            master.write_all(b">")?;
            master.flush()?;
        }
    }
}
