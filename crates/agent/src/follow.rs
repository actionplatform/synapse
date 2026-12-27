use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use synapse_protocol::{Client, Rejected, LOG_TAIL_BYTES};

const INTERVAL: Duration = Duration::from_secs(1);
const STEP: Duration = Duration::from_millis(100);

pub struct Follow {
    pub log: PathBuf,
    pub task_id: u64,
    pub agent_id: String,
    pub attempt_id: u64,
}

impl Follow {
    /// Sends the new output until `stop` is set. Gives up when the server refuses it, and sets `lost` when it took
    /// the task back.
    pub fn run(&self, client: &Client, stop: Arc<AtomicBool>, lost: Arc<AtomicBool>) {
        let mut sent = 0;

        loop {
            let mut waited = Duration::ZERO;

            while waited < INTERVAL && !stop.load(Ordering::Relaxed) {
                thread::sleep(STEP);
                waited += STEP;
            }

            let last = stop.load(Ordering::Relaxed);

            if let Err(error) = self.send(client, &mut sent) {
                if refused(&error) {
                    lost.fetch_or(taken_back(&error), Ordering::Relaxed);

                    return;
                }
            }

            if last {
                return;
            }
        }
    }

    fn send(&self, client: &Client, sent: &mut u64) -> Result<()> {
        let Some((offset, bytes)) = self.unsent(*sent)? else {
            return Ok(());
        };

        let end = offset + bytes.len() as u64;

        client.append_log(self.task_id, &self.agent_id, self.attempt_id, offset, bytes)?;
        *sent = end;

        Ok(())
    }

    fn unsent(&self, sent: u64) -> Result<Option<(u64, Vec<u8>)>> {
        let mut file = File::open(&self.log)?;
        let length = file.metadata()?.len();

        if length <= sent {
            return Ok(None);
        }

        let offset = sent.max(length.saturating_sub(LOG_TAIL_BYTES as u64));
        let mut bytes = Vec::new();

        file.seek(SeekFrom::Start(offset))?;
        file.take(length - offset).read_to_end(&mut bytes)?;

        Ok(Some((offset, bytes)))
    }
}

/// Only this answer means that the attempt no longer counts.
pub fn taken_back(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.status.as_u16() == 409)
}

/// A server without live logs answers 403, 404 or 405; 409 means the lease is gone.
fn refused(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<Rejected>()
        .is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 404 | 405 | 409))
}
