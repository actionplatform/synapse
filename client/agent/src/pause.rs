use std::time::{Duration, SystemTime};

use synapse_protocol::{spread, Rejected};

use crate::Agent;

const LOOK: Duration = Duration::from_secs(10);
const UNPAUSED: Duration = Duration::from_secs(3600);
const REPEAT: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(10);

impl Agent {
    /// Keeps a paused node in the list of the server, which otherwise hears nothing from it.
    pub(crate) fn report_pause(&self) {
        let mut known = None;
        let mut reported = false;
        let mut due = SystemTime::UNIX_EPOCH;

        while !self.control.signal.stopped() {
            let pause = self.control.signal.pause();

            if pause != known {
                known = pause;
                due = SystemTime::UNIX_EPOCH;
                reported = false;
            }

            if pause.is_some() && SystemTime::now() >= due {
                let seen = self.registration();

                match self.server.http().report_pause(&self.agent_id(), true) {
                    Ok(()) => {
                        reported = true;
                        due = SystemTime::now() + REPEAT;
                    }
                    Err(error) if self.control.heed(&error) => return,
                    Err(error) => {
                        let status = error.downcast_ref::<Rejected>().map(|rejected| rejected.status.as_u16());

                        if status == Some(404) {
                            self.register_again(seen);
                        }

                        due = SystemTime::now() + if status == Some(403) { REPEAT } else { spread(RETRY) };
                    }
                }
            }

            self.control.signal.until_pause(known, if known.is_some() { LOOK } else { UNPAUSED });
        }

        if reported {
            let _ = self.server.http().report_pause(&self.agent_id(), false);
        }
    }
}
