mod agent;
mod blocks;
mod cells;
mod commands;
mod conditions;
mod declarations;
mod inline;
mod jobs;
mod pipeline;
mod sections;
mod settings;
mod stages;
mod steps;
mod syntax;
mod translator;
mod types;
mod values;

use crate::translation::groovy::parse_groovy;
use crate::translation::plan::{Options, Plan, Translation};
use crate::translation::unsupported::Result;
use pipeline::run_pipeline;
use translator::Translator;

pub fn translate_jenkins(text: &str, options: &Options) -> Translation {
    plan(text, options).into()
}

pub fn plan(text: &str, options: &Options) -> Result<Plan> {
    run_pipeline(Translator::new(options), &parse_groovy(text)?)
}
