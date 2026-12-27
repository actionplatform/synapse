use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::{NodeLabels, Rejected};

use crate::docker::{self, Docker};
use crate::tools::Scanner;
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

/// What the machine has now, and what the server was last told.
#[derive(Default)]
pub(crate) struct Labels {
    current: NodeLabels,
    told: Option<NodeLabels>,
}

impl Labels {
    pub(crate) fn new(current: NodeLabels) -> Self {
        Self {
            current,
            told: None,
        }
    }

    /// What to register with.
    pub(crate) fn register(&self) -> NodeLabels {
        self.current.clone()
    }

    pub(crate) fn told(&mut self, labels: NodeLabels) {
        self.told = Some(labels);
    }

    /// Keeps what the machine has now, and answers it when the server does not know it.
    pub(crate) fn changed(&mut self, current: NodeLabels) -> Option<NodeLabels> {
        self.current = current;

        (self.told.as_ref() != Some(&self.current)).then(|| self.current.clone())
    }
}

impl Agent {
    /// Looks for Docker and the other tools again and again, and tells the server in place: a new registration would
    /// give the tasks of the node to other ones.
    pub(crate) fn watch_labels(self: &Arc<Self>, given: Vec<String>, mut scanner: Scanner) {
        let mut pause = CHECK;

        while self.rest(pause) {
            if self.stale.swap(false, Ordering::SeqCst) {
                scanner.forget();
            }

            let found = NodeLabels {
                labels: labels(&given, has_docker()),
                tools: scanner.scan(),
                remote_install: self.remote_install(),
            };
            let changed = self.labels().changed(found);

            pause = CHECK;

            let Some(changed) = changed else {
                continue;
            };

            match self.server.http().set_labels(&self.agent_id(), &changed) {
                Ok(()) => {
                    println!("labels changed to {}", changed.labels.join(", "));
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

    pub(crate) fn remote_install(&self) -> bool {
        self.request.shell && cfg!(any(windows, target_os = "linux")) && self.control.remote_install()
    }

    /// Makes the next look ask every tool again, at once.
    pub(crate) fn rescan(&self) {
        self.stale.store(true, Ordering::SeqCst);
    }

    /// Waits for `time`, or for a rescan, and answers whether the agent goes on.
    fn rest(&self, time: Duration) -> bool {
        let deadline = Instant::now() + time;

        while Instant::now() < deadline && !self.control.signal.stopped() && !self.stale.load(Ordering::SeqCst) {
            thread::sleep(LOOK);
        }

        !self.control.signal.stopped()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(docker: bool) -> NodeLabels {
        NodeLabels {
            labels: labels(&[], docker),
            ..NodeLabels::default()
        }
    }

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
        let mut kept = Labels::new(found(false));

        kept.told(kept.register());

        assert_eq!(kept.changed(found(false)), None);
        assert_eq!(kept.changed(found(true)), Some(found(true)));
        assert_eq!(kept.changed(found(true)), Some(found(true)));
        assert_eq!(kept.register(), found(true));

        kept.told(found(true));

        assert_eq!(kept.changed(found(true)), None);
        assert_eq!(kept.changed(found(false)), Some(found(false)));
    }
}
