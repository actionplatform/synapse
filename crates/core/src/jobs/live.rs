use synapse_protocol::LOG_TAIL_BYTES;
use tokio::sync::{Notify, Semaphore};

const READERS: usize = 64;

pub struct Readers {
    pub wake: Notify,
    pub seats: Semaphore,
}

impl Default for Readers {
    fn default() -> Self {
        Self {
            wake: Notify::new(),
            seats: Semaphore::new(READERS),
        }
    }
}

/// The end of the output of a running task. `start` is the position of its first byte in the whole output.
#[derive(Default)]
pub struct LiveLog {
    start: u64,
    data: Vec<u8>,
}

impl LiveLog {
    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn growth(&self, chunk: usize) -> u64 {
        chunk.min(LOG_TAIL_BYTES.saturating_sub(self.data.len())) as u64
    }

    /// Bytes already received are skipped, and a gap drops what was kept before it.
    pub fn append(&mut self, offset: u64, chunk: &[u8]) {
        let end = self.start.saturating_add(self.data.len() as u64);

        if offset > end {
            self.start = offset;
            self.data = chunk.to_vec();
        } else {
            let known = usize::try_from(end - offset).unwrap_or(usize::MAX);

            self.data.extend_from_slice(chunk.get(known..).unwrap_or_default());
        }

        let excess = self.data.len().saturating_sub(LOG_TAIL_BYTES);

        self.data.drain(..excess);
        self.start = self.start.saturating_add(excess as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resent_chunk_is_not_repeated() {
        let mut log = LiveLog::default();

        log.append(0, b"one ");
        log.append(0, b"one two");
        log.append(4, b"two");

        assert_eq!(log.bytes(), b"one two");
    }

    #[test]
    fn a_gap_restarts_and_only_the_tail_is_kept() {
        let mut log = LiveLog::default();

        log.append(0, b"old");
        log.append(100, b"new");

        assert_eq!(log.bytes(), b"new");

        log.append(103, &vec![b'x'; LOG_TAIL_BYTES]);

        assert_eq!(log.len(), LOG_TAIL_BYTES);
        assert_eq!(log.bytes()[0], b'x');
    }
}
