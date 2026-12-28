use super::translator::Translator;
use super::types::Source;
use crate::translation::expression::{Contexts, Item, Lookup};
use crate::translation::json::{Json, Object};
use crate::translation::plan::Notes;
use crate::translation::shell::{quote, variable, Dynamic, Value, Values};
use crate::translation::unsupported::{refuse, Result};
use indexmap::IndexSet;

pattern!(REPOSITORY, r"^([0-9A-Za-z_.-]+)/([0-9A-Za-z_.-]+)$");
pattern!(COMMIT, r"^[0-9a-f]{40}$");

fn missing(notes: &Notes, name: &str, reason: &str) -> Value {
    notes.change(format!("\"{name}\" is empty: {reason}"));

    "".into()
}

fn unknown(notes: &Notes, path: &str) -> Item {
    notes.change(format!("\"{path}\" is empty: a run from this page has no event of GitHub"));

    Item::null()
}

pub struct Origin {
    pub repository: String,
    owner: String,
    name: String,
    pub reference: String,
    full: String,
}

impl Origin {
    pub fn new(root: &Source) -> Self {
        let repository = root.repository.strip_prefix("https://github.com/").unwrap_or(&root.repository);
        let repository = repository.strip_suffix(".git").unwrap_or(repository);
        let parts = REPOSITORY.captures(repository);
        let part = |index: usize| parts.as_ref().map(|found| found[index].to_string()).unwrap_or_default();
        let reference = root.reference.clone();
        let whole = reference.is_empty() || reference.starts_with("refs/") || COMMIT.is_match(&reference);
        let full = if whole { reference.clone() } else { format!("refs/heads/{reference}") };

        Origin {
            repository: repository.to_string(),
            owner: part(1),
            name: part(2),
            reference,
            full,
        }
    }

    pub fn event(&self) -> Json {
        let owner: Object = [("login", Json::from(self.owner.as_str()))].into_iter().collect();

        let event: Object = [
            ("name", Json::from(self.name.as_str())),
            ("full_name", Json::from(self.repository.as_str())),
            ("owner", owner.into()),
        ]
        .into_iter()
        .collect();

        event.into()
    }

    pub fn owner(&self) -> Value {
        self.owner.as_str().into()
    }

    pub fn reference(&self, notes: &Notes) -> Value {
        if self.full.is_empty() {
            return missing(notes, "github.ref", "fill in the branch to give it a value");
        }

        self.full.as_str().into()
    }

    pub fn short(&self, notes: &Notes) -> Value {
        let name =
            ["refs/heads/", "refs/tags/"].iter().find_map(|start| self.reference.strip_prefix(start)).unwrap_or(&self.reference);

        if name.is_empty() {
            return missing(notes, "github.ref_name", "fill in the branch to give it a value");
        }

        name.into()
    }

    pub fn kind(&self) -> Value {
        if self.reference.starts_with("refs/tags/") { "tag" } else { "branch" }.into()
    }
}

fn github_context(translator: &Translator, inputs: &Values, job: &str) -> Lookup {
    let origin = Origin::new(&translator.root);
    let notes = translator.notes.clone();
    let inputs = Lookup::values(inputs.clone());
    let workflow = translator.workflow.clone();
    let job = job.to_string();

    Lookup::new(move |field| {
        let value: Value = match field.to_lowercase().as_str() {
            "event" => return Ok(event(&notes, &inputs, origin.event()).into()),
            "event_name" => "workflow_dispatch".into(),
            "repository" => origin.repository.as_str().into(),
            "repository_owner" => origin.owner(),
            "ref" => origin.reference(&notes),
            "ref_name" => origin.short(&notes),
            "ref_type" => origin.kind(),
            "sha" => variable("GITHUB_SHA"),
            "workspace" => variable("GITHUB_WORKSPACE"),
            "run_id" => variable("GITHUB_RUN_ID"),
            "run_number" => variable("GITHUB_RUN_NUMBER"),
            "run_attempt" => "1".into(),
            "job" => job.as_str().into(),
            "workflow" => workflow.as_str().into(),
            "actor" | "triggering_actor" => "synapse".into(),
            "server_url" => "https://github.com".into(),
            "api_url" => "https://api.github.com".into(),
            "graphql_url" => "https://api.github.com/graphql".into(),
            "env" => variable("GITHUB_ENV"),
            "path" => variable("GITHUB_PATH"),
            "token" => missing(&notes, "github.token", "Synapse gives no token, so calls to the GitHub API are anonymous"),
            _ => return Ok(unknown(&notes, &format!("github.{field}"))),
        };

        Ok(value.into())
    })
}

fn event(notes: &Notes, inputs: &Lookup, repository: Json) -> Lookup {
    let (notes, inputs) = (notes.clone(), inputs.clone());

    Lookup::new(move |field| {
        Ok(match field {
            "inputs" => inputs.clone().into(),
            "repository" => repository.clone().into(),
            _ => unknown(&notes, &format!("github.event.{field}")),
        })
    })
}

pub fn shared_contexts(translator: &Translator, inputs: &Values, job: &str) -> Contexts {
    let absent = |context: &'static str, reason: &'static str| {
        let notes = translator.notes.clone();

        Lookup::new(move |name| Ok(missing(&notes, &format!("{context}.{name}"), reason).into()))
    };

    let mut contexts = Contexts::new(&translator.budget);

    contexts.insert("github", github_context(translator, inputs, job).into());
    contexts.insert("inputs", Lookup::values(inputs.clone()).into());
    contexts.insert("secrets", absent("secrets", "Synapse keeps no secrets").into());
    contexts.insert("vars", absent("vars", "variables of the repository are not read").into());

    contexts
}

pub fn runner_context(labels: &IndexSet<String>, image: bool) -> Lookup {
    let os: Value = if image || labels.contains("linux") {
        "Linux".into()
    } else if labels.contains("windows") {
        "Windows".into()
    } else if labels.contains("macos") {
        "macOS".into()
    } else {
        variable("RUNNER_OS")
    };

    Lookup::new(move |field| {
        Ok(match field.to_lowercase().as_str() {
            "os" => os.clone().into(),
            "arch" => variable("RUNNER_ARCH").into(),
            "temp" => variable("RUNNER_TEMP").into(),
            "tool_cache" => variable("RUNNER_TOOL_CACHE").into(),
            "name" => "synapse".into(),
            "environment" => "self-hosted".into(),
            _ => Item::null(),
        })
    })
}

pub fn job_status() -> Lookup {
    Lookup::new(|field| match field {
        "status" => Ok(Dynamic::new(r#""$(sy_ok && echo success || echo failure)""#).into()),
        "services" => Ok(Lookup::new(|name| Ok(service(name).into())).into()),
        _ => refuse(format!("\"job.{field}\" is not supported")),
    })
}

fn service(name: &str) -> Lookup {
    let name = quote(name);

    Lookup::new(move |field| -> Result<Item> {
        let name = name.clone();

        Ok(match field {
            "ports" => Lookup::new(move |port| Ok(Dynamic::new(format!("\"$(sy_port {name} {})\"", quote(port))).into())).into(),
            "id" => Dynamic::new(format!("\"$sy_run\"-{name}")).into(),
            _ => Item::null(),
        })
    })
}
