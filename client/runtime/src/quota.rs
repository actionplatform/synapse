use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Instant;

const MAX_ENTRIES: usize = 100_000;
/// How much longer the task runs than its files are counted.
const SPACING: u32 = 10;

/// Watches how much a task keeps in its output directory.
pub struct Quota<'a> {
    dir: &'a Path,
    bytes: u64,
    entries: usize,
    next: Instant,
}

impl<'a> Quota<'a> {
    pub fn new(dir: &'a Path, bytes: u64) -> Self {
        Self {
            dir,
            bytes,
            entries: MAX_ENTRIES,
            next: Instant::now(),
        }
    }

    /// Whether the task keeps too much. A directory that takes long to read is read less often.
    pub fn exceeded(&mut self) -> bool {
        let started = Instant::now();

        if started < self.next {
            return false;
        }

        let exceeded = self.full();
        let spent = started.elapsed();

        self.next = Instant::now() + spent * SPACING;

        exceeded
    }

    /// Counts the files now. A folder that cannot be read counts as too much.
    pub fn full(&self) -> bool {
        let mut dirs = vec![self.dir.to_path_buf()];
        let (mut bytes, mut entries) = (0u64, 0);

        while let Some(dir) = dirs.pop() {
            let found = match fs::read_dir(dir) {
                Ok(found) => found,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(_) => return true,
            };

            for entry in found.flatten() {
                entries += 1;

                if let Ok(metadata) = entry.metadata() {
                    if metadata.is_dir() {
                        dirs.push(entry.path());
                    } else {
                        bytes = bytes.saturating_add(metadata.len());
                    }
                }

                if bytes > self.bytes || entries > self.entries {
                    return true;
                }
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_bytes_and_the_entries_of_every_folder() {
        let dir = std::env::temp_dir().join(format!("synapse-quota-{}", std::process::id()));
        let quota = |bytes, entries| Quota {
            entries,
            ..Quota::new(&dir, bytes)
        };

        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("one"), [0; 600]).unwrap();
        fs::write(dir.join("a/b/two"), [0; 600]).unwrap();

        assert!(!quota(1200, 4).exceeded());
        assert!(quota(1199, 4).exceeded());
        assert!(quota(1200, 3).exceeded());

        fs::remove_dir_all(dir).unwrap();
    }
}
