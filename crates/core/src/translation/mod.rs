#[macro_use]
mod text;

pub mod budget;
pub mod builtins;
pub mod detect;
pub mod expression;
pub mod files;
pub mod github;
pub mod groovy;
pub mod jenkins;
pub mod json;
pub mod matrix;
pub mod plan;
pub mod script;
pub mod shell;
pub mod submit;
pub mod synapse;
pub mod unsupported;
pub mod yaml;

pub use detect::{detect, Format};
pub use files::Files;
pub use github::translate_github;
pub use jenkins::translate_jenkins;
pub use plan::{Note, Options, Parameter, Plan, Problem, Read, Stage, Translation};
pub use submit::translate;
