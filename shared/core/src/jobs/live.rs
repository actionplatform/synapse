use synapse_protocol::LOG_TAIL_BYTES;
use tokio::sync::Semaphore;

const READERS: usize = 64;

pub struct Readers {
    pub seats: Semaphore,
}

impl Default for Readers {
    fn default() -> Self {
        Self {
            seats: Semaphore::new(READERS),
        }
    }
}

/// The end of the output of a running task. `start` is the position of its first byte in the whole output, and the first
/// `spent` bytes of `data` are no longer part of it.
#[derive(Default)]
pub struct LiveLog {
    start: u64,
    data: Vec<u8>,
    spent: usize,
}

impl LiveLog {
    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn len(&self) -> usize {
        self.data.len() - self.spent
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data[self.spent..]
    }

    pub fn growth(&self, chunk: usize) -> u64 {
        chunk.min(LOG_TAIL_BYTES.saturating_sub(self.len())) as u64
    }

    /// Bytes already received are skipped, and a gap drops what was kept before it.
    pub fn append(&mut self, offset: u64, chunk: &[u8]) {
        let end = self.start.saturating_add(self.len() as u64);

        if offset > end {
            self.start = offset;
            self.data = chunk.to_vec();
            self.spent = 0;
        } else {
            let known = usize::try_from(end - offset).unwrap_or(usize::MAX);

            self.data.extend_from_slice(chunk.get(known..).unwrap_or_default());
        }

        let excess = self.len().saturating_sub(LOG_TAIL_BYTES);

        self.spent += excess;
        self.start = self.start.saturating_add(excess as u64);

        if self.spent >= LOG_TAIL_BYTES {
            self.data.drain(..self.spent);
            self.spent = 0;
        }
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

    #[test]
    fn small_chunks_leave_the_same_tail_as_one_large_chunk() {
        let whole: Vec<u8> = (0..3 * LOG_TAIL_BYTES + 77).map(|number| (number % 251) as u8).collect();
        let mut log = LiveLog::default();

        for (number, chunk) in whole.chunks(1000).enumerate() {
            log.append(number as u64 * 1000, chunk);

            assert!(log.data.len() < 2 * LOG_TAIL_BYTES + 1000);
        }

        assert_eq!(log.start(), (whole.len() - LOG_TAIL_BYTES) as u64);
        assert_eq!((log.len(), log.bytes()), (LOG_TAIL_BYTES, &whole[whole.len() - LOG_TAIL_BYTES..]));
    }
}
