mod application;
mod keys;
mod nonces;
mod password;
mod rate;
mod registry;
mod sessions;
#[cfg(test)]
mod tests;

use http::StatusCode;
use synapse_protocol::NODE_REVOKED;

use crate::limits::Denied;

pub use application::{Application, Signatory};
pub use nonces::Nonces;
pub use password::{new_owner, write_local_key, Accounts};
pub use rate::Rates;
pub use registry::{Newcomers, Owner, Registry};
pub use sessions::{digest, SESSION_SECS, SHARE_SECS};

pub(crate) use application::cost;

pub const BAD_NODE: Denied = (StatusCode::UNAUTHORIZED, "this node is not admitted");
pub const REVOKED: Denied = (StatusCode::UNAUTHORIZED, NODE_REVOKED);
pub const NO_OWNER: Denied = (StatusCode::CONFLICT, "this cluster has no owner");
const BAD_LOGIN: Denied = (StatusCode::UNAUTHORIZED, "wrong email or password");
const BAD_CODE: Denied = (StatusCode::UNAUTHORIZED, "this code was used or is too old: start again");
const EMAIL_TAKEN: Denied = (StatusCode::CONFLICT, "this email already has a cluster on this server");
const OWNED: Denied = (StatusCode::CONFLICT, "this cluster already has an owner");
