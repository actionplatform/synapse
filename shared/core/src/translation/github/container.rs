use indexmap::IndexSet;

use super::condition::NONE;
use super::translator::Translator;
use super::values::{arguments, evaluated, known, many, record};
use super::variables::variables;
use crate::translation::expression::{template, Contexts};
use crate::translation::json::Json;
use crate::translation::script::container_image;
use crate::translation::shell::quote;
use crate::translation::unsupported::Result;

pub fn runner_labels(translator: &Translator, value: &Json, place: &str) -> IndexSet<String> {
    let names = match value {
        Json::Object(object) => object.get("labels"),
        value => Some(value),
    };

    let is = |name: &str, system: &str| name.strip_prefix(system).is_some_and(|rest| rest.is_empty() || rest.starts_with('-'));
    let mut labels = IndexSet::new();

    for raw in many(names) {
        let name = raw.to_lowercase();

        if name == "self-hosted" || name.is_empty() {
            continue;
        }

        if matches!(name.as_str(), "x64" | "x86" | "arm" | "arm64") {
            translator.notes.change(format!("{place}: the processor \"{raw}\" is not checked, any processor is accepted"));
        } else if is(&name, "ubuntu") {
            translator.notes.change(format!(
                "\"{raw}\" is any node that runs commands. The tools preinstalled on GitHub are not there: a step uses what the node has"
            ));
        } else if is(&name, "windows") {
            labels.insert("windows".to_string());
        } else if is(&name, "macos") {
            labels.insert("macos".to_string());
        } else {
            labels.insert(if name == "linux" { name } else { raw });
        }
    }

    labels
}

pub fn service_line(translator: &mut Translator, name: &str, raw: &Json, contexts: &Contexts) -> Result<Option<String>> {
    let spec = record(Some(raw));
    let image = known(evaluated(spec.get("image"), contexts, NONE)?, "the image of a service")?.string();

    if image.is_empty() {
        return Ok(None);
    }

    let mut args = vec![quote(name)];

    for (field, option) in [("ports", "-p"), ("volumes", "-v")] {
        for item in many(spec.get(field)) {
            args.push(format!("{option} {}", template(&item, contexts, NONE)?.word()));
        }
    }

    for (item, value) in variables(spec.get("env"), contexts, NONE)? {
        args.push(format!("-e {}{}", quote(&format!("{item}=")), value.word()));
    }

    let options = known(evaluated(spec.get("options"), contexts, NONE)?, "the options of a service")?.string();

    args.extend(arguments(&options, &contexts.budget)?);
    args.push(quote(&image));
    translator.sources.insert(container_image(&image));

    Ok(Some(format!("sy_service {} || sy_code=1", args.join(" "))))
}
