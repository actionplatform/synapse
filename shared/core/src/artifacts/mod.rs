mod batches;
mod files;
mod handover;
mod modules;
mod patch;

pub use batches::batches;
pub use patch::{matching, patch, patterns};

pub(crate) use handover::digest;
pub(crate) use modules::Module;
