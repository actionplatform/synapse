use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::server::Content;

/// The most that a command sends of its log.
pub const MAX_LOG: u64 = 16 << 20;
const NOTE_BYTES: u64 = 256;

/// What goes to the server of a log: all of it, or its start and its end with a note between them.
pub struct Excerpt {
    log: PathBuf,
    size: u64,
    head: u64,
    note: String,
    tail: u64,
}

impl Excerpt {
    pub fn of(log: &Path, limit: u64) -> io::Result<Self> {
        let size = fs::metadata(log)?.len();
        let log = log.to_path_buf();

        if size <= limit {
            return Ok(Self {
                log,
                size,
                head: size,
                note: String::new(),
                tail: 0,
            });
        }

        let kept = limit.saturating_sub(NOTE_BYTES);
        let head = kept / 4;

        Ok(Self {
            log,
            size,
            head,
            note: format!(
                "\n[{} of {size} bytes left out: a log keeps {limit} bytes. Write long output to a file and return it as an artifact]\n",
                size - kept
            ),
            tail: kept - head,
        })
    }

    pub fn open(&self) -> io::Result<Content> {
        let head = File::open(&self.log)?.take(self.head);
        let mut tail = File::open(&self.log)?;

        tail.seek(SeekFrom::Start(self.size - self.tail))?;

        let size = self.head + self.note.len() as u64 + self.tail;
        let content = head.chain(Cursor::new(self.note.clone())).chain(tail.take(self.tail));

        Ok((size, Box::new(content)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::private_dir;

    fn read(log: &Path, limit: u64) -> String {
        let (size, mut content) = Excerpt::of(log, limit).unwrap().open().unwrap();
        let mut text = String::new();

        content.read_to_string(&mut text).unwrap();

        assert_eq!(size, text.len() as u64);

        text
    }

    #[test]
    fn a_long_log_keeps_its_start_and_its_end() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let log = dir.join("log");
        let whole = format!("first{}last", "x".repeat(5000));

        fs::write(&log, &whole).unwrap();

        assert_eq!(read(&log, 5009), whole);

        let short = read(&log, 1000);

        assert!(short.len() <= 1000 && short.starts_with("first") && short.ends_with("last"), "{short}");
        assert!(short.contains("[4265 of 5009 bytes left out: a log keeps 1000 bytes."), "{short}");

        fs::write(&log, "").unwrap();
        assert_eq!(read(&log, 1000), "");

        fs::remove_dir_all(dir).unwrap();
    }
}
