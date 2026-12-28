use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_core::nodes::labels;
use synapse_protocol::{NodeLabels, Rejected};

use crate::docker::{self, Docker};
use crate::tools::Scanner;
use crate::{Agent, LOOK};

const CHECK: Duration = Duration::from_secs(15);
const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(300);

pub(crate) fn has_docker() -> bool {
    docker::state() == Docker::Running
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
