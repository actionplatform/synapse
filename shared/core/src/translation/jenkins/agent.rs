use std::rc::Rc;

use super::syntax::calls;
use super::translator::Translator;
use super::types::{Agent, Context};
use super::values::constant;
use crate::translation::groovy::{literal, Call};
use crate::translation::script::container_image;
use crate::translation::text::trim;
use crate::translation::unsupported::{refuse, Result};

pattern!(GROUPED, r"^\(([^\n\r\x{2028}\x{2029}]*)\)$");

const SYSTEMS: [&str; 4] = ["linux", "windows", "macos", "docker"];
const DOCKER_SETTINGS: [&str; 4] = ["image", "label", "reuseNode", "alwaysPull"];

pub fn read_agent(
    translator: &mut Translator,
    section: &Call,
    context: &Context,
    inherited: Option<Agent>,
) -> Result<Option<Agent>> {
    if let Some(plain) = section.first() {
        let kind = literal(Some(plain))?;

        return match kind.as_str() {
            "any" => Ok(Some(Agent::default())),
            "none" => Ok(None),
            _ => refuse(format!("the agent \"{kind}\" is not supported")),
        };
    }

    let mut agent = Agent::default();

    for item in calls(section.statements()) {
        let inner: Vec<&Rc<Call>> = calls(item.statements()).collect();
        let setting = |name: &str| inner.iter().find(|entry| entry.name == name).and_then(|entry| entry.first());

        match item.name.as_str() {
            "label" | "node" => {
                let label = if item.name == "label" { item.first() } else { setting("label") };
                let label = constant(translator, label, context, "the label")?;

                agent.labels.extend(agent_labels(translator, &label, &context.place)?);
            }
            "docker" => {
                agent.image = constant(translator, item.first().or_else(|| setting("image")), context, "the image")?;

                let label = constant(translator, setting("label"), context, "the label")?;

                agent.labels.extend(agent_labels(translator, &label, &context.place)?);

                for entry in inner.iter().filter(|entry| !DOCKER_SETTINGS.contains(&entry.name.as_str())) {
                    translator.notes.change(format!("{}: \"{}\" of the Docker agent has no effect", context.place, entry.name));
                }
            }
            name => return refuse(format!("the agent \"{name}\" is not supported")),
        }
    }

    if !agent.image.is_empty() {
        translator.sources.insert(container_image(&agent.image));
    }

    Ok(if agent.labels.is_empty() && agent.image.is_empty() { inherited } else { Some(agent) })
}

fn agent_labels(translator: &Translator, text: &str, place: &str) -> Result<Vec<String>> {
    if text.contains("||") {
        return refuse(format!("the label \"{text}\" is a choice, Synapse needs one label"));
    }

    let mut labels = Vec::new();

    for part in text.split("&&") {
        let part = trim(part);
        let label = GROUPED.captures(part).map_or(part, |found| found.get(1).expect("a group").as_str());

        if label.starts_with('!') {
            translator.notes.change(format!("{place}: the label \"{label}\" has no effect, any node is accepted"));
        } else if SYSTEMS.iter().any(|system| label.eq_ignore_ascii_case(system)) {
            labels.push(label.to_ascii_lowercase());
        } else if !label.is_empty() {
            labels.push(label.to_string());
        }
    }

    Ok(labels)
}
