//! In-memory scripted transport for unit tests.
//!
//! Responses are handed out in order; each read returns the next whole
//! response. Writes are recorded for assertions.

use super::Transport;
use std::collections::VecDeque;
use std::io;
use std::time::Duration;

pub struct MockTransport {
    script: VecDeque<Vec<u8>>,
    sent: Vec<String>,
    timeout: Duration,
}

impl MockTransport {
    /// Each response is the exact bytes the "adapter" sends; include the `>`
    /// prompt yourself, e.g. `"OK\r\r>"`.
    pub fn new(responses: &[&str]) -> Self {
        Self {
            script: responses.iter().map(|s| s.as_bytes().to_vec()).collect(),
            sent: Vec::new(),
            timeout: Duration::from_millis(100),
        }
    }

    /// Commands written to the device so far (as strings).
    pub fn sent(&self) -> &[String] {
        &self.sent
    }
}

impl Transport for MockTransport {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        self.sent.push(
            String::from_utf8_lossy(data)
                .trim_end_matches('\r')
                .to_string(),
        );
        Ok(())
    }

    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(next) = self.script.pop_front() else {
            return Ok(0); // end of script = EOF
        };
        let n = next.len().min(buf.len());
        buf[..n].copy_from_slice(&next[..n]);
        if n < next.len() {
            // keep the remainder for the next read
            self.script.push_front(next[n..].to_vec());
        }
        Ok(n)
    }

    fn set_read_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        self.timeout = timeout;
        Ok(())
    }

    fn describe(&self) -> String {
        "mock".to_string()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
