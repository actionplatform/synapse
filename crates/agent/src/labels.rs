use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::Rejected;

use crate::docker::{self, Docker};
use crate::{Agent, LOOK};

const CHECK: Duration = Duration::from_secs(15);
const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(300);

/// The labels of the node: those it was given, its system, and `docker` while an engine answers.
pub(crate) fn labels(given: &[String], docker: bool) -> Vec<String> {
    let mut labels = given.to_vec();
    labels.push(std::env::consts::OS.into());

    if docker {
        labels.push("docker".into());
    }

    labels.sort();
    labels.dedup();

    labels
}

pub(crate) fn has_docker() -> bool {
    docker::state() == Docker::Running
}

/// The labels the machine has now, and those the server was last told.
#[derive(Default)]
pub(crate) struct Labels {
    current: Vec<String>,
    told: Vec<String>,
}

impl Labels {
    pub(crate) fn new(current: Vec<String>) -> Self {
        Self {
            current,
            told: Vec::new(),
        }
    }

    /// The labels to register with.
    pub(crate) fn register(&self) -> Vec<String> {
        self.current.clone()
    }

    pub(crate) fn told(&mut self, labels: Vec<String>) {
        self.told = labels;
    }

    /// Keeps what the machine has now, and answers it when the server does not know it.
    pub(crate) fn changed(&mut self, current: Vec<String>) -> Option<Vec<String>> {
        self.current = current;

        (self.current != self.told).then(|| self.current.clone())
    }
}

impl Agent {
    /// Looks for Docker again and again, and changes the labels of the node in place: a new registration would give
    /// its tasks to other nodes.
    pub(crate) fn watch_labels(&self, given: Vec<String>) {
        let mut pause = CHECK;

        while self.rest(pause) {
            let found = labels(&given, has_docker());
            let changed = self.labels().changed(found);

            pause = CHECK;

            let Some(changed) = changed else {
                continue;
            };

            match self.server.http().set_labels(&self.agent_id(), &changed) {
                Ok(()) => {
                    println!("labels changed to {}", changed.join(", "));
                    self.labels().told(changed);
                }
                Err(error) if self.control.heed(&error) => return,
                Err(error) => {
                    let unsupported =
                        error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 404 | 405));

                    if unsupported {
                        pause = UNSUPPORTED_PAUSE;
                    }

                    eprintln!("could not change the labels: {error:#}");
                }
            }
        }
    }

    /// Waits for `time`, and answers whether the agent goes on.
    fn rest(&self, time: Duration) -> bool {
        let deadline = Instant::now() + time;

        while Instant::now() < deadline && !self.control.signal.stopped() {
            thread::sleep(LOOK);
        }

        !self.control.signal.stopped()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_is_a_label_only_while_its_engine_answers() {
        let given = vec!["desktop".to_string(), "desktop".to_string()];
        let mut without = vec!["desktop".to_string(), std::env::consts::OS.to_string()];

        without.sort();

        assert_eq!(labels(&given, false), without);
        assert!(labels(&given, true).contains(&"docker".to_string()));
        assert_eq!(labels(&given, true).len(), 3);
    }

    #[test]
    fn the_server_is_told_each_change_until_it_answers() {
        let plain = labels(&[], false);
        let docker = labels(&[], true);
        let mut kept = Labels::new(plain.clone());

        kept.told(kept.register());

        assert_eq!(kept.changed(plain.clone()), None);
        assert_eq!(kept.changed(docker.clone()), Some(docker.clone()));
        assert_eq!(kept.changed(docker.clone()), Some(docker.clone()));
        assert_eq!(kept.register(), docker);

        kept.told(docker.clone());

        assert_eq!(kept.changed(docker.clone()), None);
        assert_eq!(kept.changed(plain.clone()), Some(plain));
    }
}
