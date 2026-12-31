//! PTY transport (Unix) — client end of a PTY served by `obd-sim --pty`.

use super::Transport;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::time::Duration;

pub struct PtyTransport {
    file: File,
    name: String,
}

impl PtyTransport {
    pub fn open(path: &str, timeout: Duration) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        set_raw_with_vtime(file.as_raw_fd(), timeout)?;
        Ok(Self {
            file,
            name: format!("pty:{path}"),
        })
    }
}

fn set_raw_with_vtime(fd: i32, timeout: Duration) -> io::Result<()> {
    unsafe {
        let mut tio: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut tio) != 0 {
            return Err(io::Error::last_os_error());
        }
        libc::cfmakeraw(&mut tio);
        // VMIN=0, VTIME=n (units of 100 ms): read returns 0 after the timeout.
        tio.c_cc[libc::VMIN] = 0;
        tio.c_cc[libc::VTIME] = (timeout.as_millis() / 100).clamp(1, 255) as libc::cc_t;
        if libc::tcsetattr(fd, libc::TCSANOW, &tio) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

impl Transport for PtyTransport {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        io::Write::write_all(&mut self.file, data)
    }

    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match io::Read::read(&mut self.file, buf) {
            // A tty with VMIN=0/VTIME=n returns 0 bytes on timeout; there is no
            // meaningful EOF before the master side dies (which surfaces as EIO).
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "pty read timeout",
            )),
            other => other,
        }
    }

    fn set_read_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        set_raw_with_vtime(self.file.as_raw_fd(), timeout)
    }

    fn describe(&self) -> String {
        self.name.clone()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
