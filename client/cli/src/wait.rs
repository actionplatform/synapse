use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use synapse_protocol::Rejected;

const FIRST: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(5);
const AWAY: Duration = Duration::from_secs(300);
const TOO_MANY_REQUESTS: u16 = 429;

/// The pause between two questions, which grows while nothing changes.
pub struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(FIRST)
    }
}

impl Backoff {
    pub fn pause(&mut self) {
        thread::sleep(self.next());
    }

    pub fn reset(&mut self) {
        self.0 = FIRST;
    }

    fn next(&mut self) -> Duration {
        let pause = self.0;

        self.0 = (pause * 2).min(LONGEST);

        pause
    }
}

/// Asks again while the server cannot be reached or says it is busy. Only for questions that change nothing.
pub fn patient<T>(mut ask: impl FnMut() -> Result<T>) -> Result<T> {
    let mut backoff = Backoff::default();
    let mut since = None;

    loop {
        let error = match ask() {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };

        if !passing(&error) {
            return Err(error);
        }

        let first = *since.get_or_insert_with(|| {
            eprintln!("\nno answer from the server, trying again: {error:#}");

            Instant::now()
        });

        if first.elapsed() >= AWAY {
            return Err(error);
        }

        backoff.pause();
    }
}

fn passing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<Rejected>()
        .is_none_or(|rejected| rejected.status.is_server_error() || rejected.status.as_u16() == TOO_MANY_REQUESTS)
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    #[test]
    fn the_pause_doubles_up_to_its_longest() {
        let mut backoff = Backoff::default();
        let pauses: Vec<u128> = (0..8).map(|_| backoff.next().as_millis()).collect();

        assert_eq!(pauses, [100, 200, 400, 800, 1600, 3200, 5000, 5000]);

        backoff.reset();

        assert_eq!(backoff.next(), FIRST);
    }

    #[test]
    fn a_lost_connection_is_waited_out() {
        let mut failures = 2;

        let answer = patient(|| match failures {
            0 => Ok(7),
            _ => {
                failures -= 1;

                Err(anyhow!("connection refused"))
            }
        });

        assert_eq!(answer.unwrap(), 7);
    }
}
