//! JSONL traffic log — every byte on the wire, from the first session.
//! Replay consumes the same format the CLI writes.

use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

pub const LOG_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrafficRecord {
    pub v: u32,
    /// Microseconds since the Unix epoch.
    pub ts_us: u64,
    /// "tx" (to adapter), "rx" (from adapter) or "note".
    pub dir: String,
    pub text: String,
}

pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

pub struct TrafficWriter<W: Write> {
    w: W,
}

impl<W: Write> TrafficWriter<W> {
    pub fn new(w: W) -> Self {
        Self { w }
    }

    pub fn record(&mut self, dir: &str, text: &str) -> io::Result<()> {
        let rec = TrafficRecord {
            v: LOG_VERSION,
            ts_us: now_us(),
            dir: dir.to_string(),
            text: text.to_string(),
        };
        serde_json::to_writer(&mut self.w, &rec)?;
        self.w.write_all(b"\n")?;
        self.w.flush()
    }

    pub fn into_inner(self) -> W {
        self.w
    }
}

pub struct TrafficReader<R: Read> {
    r: BufReader<R>,
}

impl<R: Read> TrafficReader<R> {
    pub fn new(r: R) -> Self {
        Self {
            r: BufReader::new(r),
        }
    }

    pub fn next_record(&mut self) -> io::Result<Option<TrafficRecord>> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.r.read_line(&mut line)?;
            if n == 0 {
                return Ok(None);
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let rec = serde_json::from_str(trimmed)?;
            return Ok(Some(rec));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn roundtrip() {
        let mut buf = Vec::new();
        {
            let mut w = TrafficWriter::new(&mut buf);
            w.record("tx", "ATZ").unwrap();
            w.record("rx", "ELM327 v1.5").unwrap();
            w.record("note", "hello world").unwrap();
        }
        let mut r = TrafficReader::new(Cursor::new(buf));
        let a = r.next_record().unwrap().unwrap();
        let b = r.next_record().unwrap().unwrap();
        let c = r.next_record().unwrap().unwrap();
        assert_eq!((a.dir.as_str(), a.text.as_str()), ("tx", "ATZ"));
        assert_eq!((b.dir.as_str(), b.text.as_str()), ("rx", "ELM327 v1.5"));
        assert_eq!(c.dir, "note");
        assert_eq!(c.v, LOG_VERSION);
        assert!(r.next_record().unwrap().is_none());
    }
}
