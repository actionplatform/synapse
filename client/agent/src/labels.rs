use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use synapse_core::nodes::labels;
use synapse_protocol::{NodeLabels, Rejected};

use crate::docker::{self, Docker};
use crate::tools::Scanner;
use crate::Agent;

const CHECK: Duration = Duration::from_secs(60);
const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(300);

fn has_docker() -> bool {
    docker::state() == Docker::Running
}

impl Agent {
    /// Looks for Docker and the other tools again and again, and tells the server in place: a new registration would
    /// give the tasks of the node to other ones.
    pub(crate) fn watch_labels(self: &Arc<Self>, given: Vec<String>, mut scanner: Scanner) {
        let mut pause = Duration::ZERO;

        while self.control.signal.until_call(pause) {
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
                    tracing::info!("labels changed to {}", changed.labels.join(", "));
                    self.labels().told(changed);
                }
                Err(error) if self.control.heed(&error) => return,
                Err(error) => {
                    let unsupported =
                        error.downcast_ref::<Rejected>().is_some_and(|rejected| matches!(rejected.status.as_u16(), 404 | 405));

                    if unsupported {
                        pause = UNSUPPORTED_PAUSE;
                    }

                    tracing::warn!("could not change the labels: {error:#}");
                }
            }
        }
    }

    pub(crate) fn remote_install(&self) -> bool {
        self.request.shell && self.control.remote_install() && crate::install::able()
    }

    /// Makes the next look ask every tool again, at once.
    pub(crate) fn rescan(&self) {
        self.stale.store(true, Ordering::SeqCst);
        self.control.signal.call();
    }
}
