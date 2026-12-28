mod batches;
mod content;
mod files;
mod handover;
mod modules;
mod patch;

pub use batches::batches;
pub use content::{Content, Place};
pub use patch::{matching, patch, patterns};

pub(crate) use handover::digest;
pub(crate) use modules::Module;
