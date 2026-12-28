use std::sync::Mutex;
use std::time::{Duration, Instant};

use synapse_protocol::spread;

const FIRST: Duration = Duration::from_secs(3);
const MOST: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Round {
    failures: u32,
    until: Option<Instant>,
}

/// The wait after a poll that failed, shared by the slots of an agent.
#[derive(Default)]
pub struct Retry(Mutex<Round>);

impl Retry {
    /// The time to wait. Slots that fail during the same wait do not make it longer.
    pub fn failed(&self) -> Duration {
        let mut round = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();

        if let Some(until) = round.until.filter(|until| *until > now) {
            return until - now;
        }

        let wait = spread(FIRST.saturating_mul(1 << round.failures.min(4)).min(MOST));

        round.failures += 1;
        round.until = Some(now + wait);

        wait
    }

    pub fn passed(&self) {
        *self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Round::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_that_failed_together_come_back_apart() {
        let mut steps = [0; 60];

        for _ in 0..100 {
            let wait = Retry::default().failed();

            assert!(wait >= FIRST / 2 && wait <= FIRST * 3 / 2, "{wait:?}");

            steps[wait.as_millis() as usize / 100] += 1;
        }

        assert!(steps.iter().all(|requests| *requests <= 20), "{steps:?}");
    }

    #[test]
    fn the_slots_of_an_agent_wait_together() {
        let retry = Retry::default();
        let first = retry.failed();

        for _ in 0..50 {
            assert!(retry.failed() <= first);
        }

        assert_eq!(retry.0.lock().unwrap().failures, 1);

        retry.passed();

        assert_eq!(retry.0.lock().unwrap().failures, 0);
    }
}
