mod installs;
mod labels;
mod machine;
mod members;
mod placement;
mod plan;
mod portable;
mod seats;
mod trust;
mod usage;

use http::StatusCode;
use synapse_protocol::NODE_REPLACED;

use crate::limits::Denied;

pub use installs::{known_tool, NOT_CONNECTED};
pub use labels::{labels, Labels};
pub use machine::{declared_memory, pace, slots};
pub use members::check_registration;
pub use placement::Rules;
pub use plan::{installs_any, plan, Rights, Step};
pub use portable::{dirs, root, steps, PORTABLE};

pub(crate) use placement::{yields, Agent, Load, PATIENCE};
pub(crate) use seats::Seats;
#[cfg(test)]
pub(crate) use trust::{spared, TRUSTED};
pub(crate) use trust::{Trust, QUORUM};

pub const NO_AGENT: Denied = (StatusCode::NOT_FOUND, "no such agent");
pub const NOT_YOURS: Denied = (StatusCode::FORBIDDEN, "this agent id belongs to another node");
const REPLACED: Denied = (StatusCode::CONFLICT, NODE_REPLACED);
