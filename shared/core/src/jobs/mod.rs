mod away;
mod cleanup;
mod excerpt;
mod history;
mod lease;
mod live;
mod queue;
mod record;
mod settled;
mod task;
mod view;
mod waiting;

use http::StatusCode;

use crate::limits::Denied;

pub use away::{SavedJob, SavedTasks, Wanted};
pub use excerpt::excerpt;
pub use history::{chunk, ChunkQuery, JobDetail, JobPage, JobQuery, LogChunk, TaskPage, TaskQuery};
pub use lease::Sender;
pub use queue::ReadyJob;
pub use settled::settled;
pub use waiting::Queue;

pub(crate) use history::{Jobs, DONE, FAILED, PENDING, RUNNING, STAGING};
pub(crate) use live::Readers;
#[cfg(test)]
pub(crate) use task::{backoff, MAX_LOSSES};
pub(crate) use task::{chance, file_size, Status, Task, Vote, SET_ASIDE};

pub const LOG_NAME: &str = "output.log";

pub const NO_TASK: Denied = (StatusCode::NOT_FOUND, "no such task");
pub const NOT_LEASED: Denied = (StatusCode::CONFLICT, "the task is not leased to this agent");
pub const NO_JOB: Denied = (StatusCode::NOT_FOUND, "no such job");
pub const NO_INPUT: Denied = (StatusCode::NOT_FOUND, "no such input");
const ENDED: Denied = (StatusCode::CONFLICT, "the job already ended");
const NOT_ENDED: Denied = (StatusCode::CONFLICT, "the job has not ended: cancel it, or wait for its end");
const AWAITED: Denied = (StatusCode::CONFLICT, "a job that has not started will read these files");
/// The caller asks again, and the tasks are back by then.
pub(crate) const AWAY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "the tasks of this job are being read, try again");
const NOT_SET_ASIDE: Denied = (StatusCode::CONFLICT, "the task is not in quarantine");
