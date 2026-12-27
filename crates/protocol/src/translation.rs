use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::workflow::NewStage;

/// A pipeline file to turn into stages.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct NewTranslation {
    pub text: String,
    /// Where the code of the pipeline is, `owner/name` or a Git URL.
    #[serde(default)]
    pub repository: String,
    #[serde(default, rename = "ref")]
    pub reference: String,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Synapse,
    Github,
    Jenkins,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Something of the pipeline is left out.
    Gap,
    /// Something of the pipeline works in another way.
    Change,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Note {
    pub level: Level,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    String,
    Boolean,
    Choice,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub options: Vec<String>,
    pub value: String,
    pub required: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Problem {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => write!(out, "line {line}, column {column}: {}", self.message),
            (Some(line), None) => write!(out, "line {line}: {}", self.message),
            _ => out.write_str(&self.message),
        }
    }
}

/// The stages of a pipeline, ready to send as a workflow, and what to know before they run.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TranslationInfo {
    pub format: Format,
    pub stages: Vec<NewStage>,
    pub notes: Vec<Note>,
    pub parameters: Vec<Parameter>,
    /// Code of other people that the nodes download and run.
    pub sources: Vec<String>,
    /// The pipeline needs the code of its repository.
    pub checkout: bool,
    #[serde(default)]
    pub problem: Option<Problem>,
}
