use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use synapse_protocol::{Rejected, LOG_TAIL_BYTES};

use crate::server::Server;

const INTERVAL: Duration = Duration::from_secs(1);

pub struct Follow {
    pub log: PathBuf,
    pub task_id: u64,
    pub agent_id: String,
    pub attempt_id: u64,
}

impl Follow {
    /// Sends the new output until the sender of `stop` is dropped. Gives up when the server refuses it, and sets `lost` when it took
    /// the task back.
    pub fn run(&self, server: &Server, stop: Receiver<()>, lost: Arc<AtomicBool>) {
        let mut sent = 0;
        let mut file = None;

        loop {
            let last = stop.recv_timeout(INTERVAL) != Err(RecvTimeoutError::Timeout);

            if let Err(error) = self.send(server, &mut file, &mut sent) {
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

    fn send(&self, server: &Server, file: &mut Option<File>, sent: &mut u64) -> Result<()> {
        if file.is_none() {
            *file = Some(File::open(&self.log)?);
        }

        let Some(file) = file else {
            return Ok(());
        };

        let Some((offset, bytes)) = unsent(file, *sent)? else {
            return Ok(());
        };

        let end = offset + bytes.len() as u64;

        server.append_log(self.task_id, &self.agent_id, self.attempt_id, offset, bytes)?;
        *sent = end;

        Ok(())
    }
}

fn unsent(file: &mut File, sent: u64) -> Result<Option<(u64, Vec<u8>)>> {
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

/// Only this answer means that the attempt no longer counts.
fn taken_back(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| rejected.status.as_u16() == 409)
}

/// A server without live logs answers 403, 404 or 405; 409 means the lease is gone.
fn refused(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 403 | 404 | 405 | 409))
}
