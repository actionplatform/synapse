mod support;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use support::{field, items, json, load, own};
use synapse_core::translation::json::{Json, Object};
use synapse_core::translation::{translate_github, translate_jenkins, Options};

const STUB: &str = "name: stub\nruns:\n  using: node24\n  main: dist/index.js\n";

fn dashboard(path: &str) -> PathBuf {
    own("dashboard").join(path)
}

fn text(case: &Json, name: &str) -> Option<String> {
    field(case, name).map(Json::string)
}

fn read(case: &Json, repository: &str, path: &str) -> Result<Option<String>, String> {
    if repository == "acme/fails" {
        return Err("GitHub answered 500\nfor a file".into());
    }

    let places = match text(case, "local") {
        Some(local) => vec![dashboard(&format!("{local}/{path}"))],
        None => vec![own(&format!("repositories/{repository}/{path}")), dashboard(&format!("pipelines/{repository}/{path}"))],
    };

    let found = places.iter().find_map(|place| fs::read_to_string(place).ok());

    Ok(found.or_else(|| field(case, "stub").map(|_| STUB.to_string())))
}

fn compact(stage: &Json) -> Json {
    let command = field(stage, "command").expect("a command").string();

    let Some(end) = command.find("\ntrap '") else {
        return stage.clone();
    };

    let functions: Vec<&str> = command[..end]
        .lines()
        .filter(|line| line.starts_with("sy_"))
        .filter_map(|line| line.split_once("()"))
        .map(|(name, _)| name)
        .collect();

    let Json::Object(stage) = stage else {
        panic!("not a stage");
    };

    let mut short = Object::clone(stage);
    let digest: String = Sha256::digest(command.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();

    short.insert("command", command[end + 1..].into());
    short.insert("functions", functions.join(" ").into());
    short.insert("sha256", digest.into());

    short.into()
}

fn rendered(translation: &synapse_core::translation::Translation) -> String {
    let value = Json::parse(&serde_json::to_string(translation).expect("JSON")).expect("JSON");
    let plan = field(&value, "plan").expect("a plan");
    let stages = items(field(plan, "stages").expect("stages"));
    let stages: Vec<Json> =
        stages.iter().map(|entry| Json::from(vec![items(entry)[0].clone(), compact(&items(entry)[1])])).collect();

    let Json::Object(plan) = plan else {
        panic!("not a plan");
    };

    let mut plan = Object::clone(plan);

    plan.insert("stages", stages.into());

    let value: Object =
        [("plan", plan.into()), ("problem", field(&value, "problem").expect("a problem").clone())].into_iter().collect();

    format!("{}\n", Json::from(value).stringify(2))
}

fn difference(expected: &str, actual: &str) -> Option<String> {
    if expected == actual {
        return None;
    }

    let (left, right): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), actual.lines().collect());
    let line = left.iter().zip(&right).take_while(|(left, right)| left == right).count();
    let show = |lines: &[&str]| lines.get(line).copied().unwrap_or("(end)").replace("\\n", "\n    ");

    Some(format!("line {}\n  expected {}\n  actual   {}", line + 1, show(&left), show(&right)))
}

#[test]
fn matches_the_reference_translator() {
    let mut failures = Vec::new();

    for case in items(&json("cases.json")) {
        let name = text(case, "name").expect("a name");

        let source = match text(case, "dashboard") {
            Some(path) => dashboard(&path),
            None => own(&format!("workflows/{}", text(case, "workflow").expect("a workflow"))),
        };

        let inputs: HashMap<String, String> = match field(case, "inputs") {
            Some(Json::Object(inputs)) => inputs.iter().map(|(name, value)| (name.clone(), value.string())).collect(),
            _ => HashMap::new(),
        };

        let options = Options {
            repository: text(case, "repository").unwrap_or_default(),
            reference: text(case, "ref").unwrap_or_default(),
            inputs,
            read: &|repository, _, path| read(case, repository, path),
        };

        let translate = match text(case, "format").as_deref() {
            Some("jenkins") => translate_jenkins,
            _ => translate_github,
        };

        let actual = rendered(&translate(&load(source), &options));

        if let Some(difference) = difference(&load(own(&format!("expected/{name}.json"))), &actual) {
            failures.push(format!("{name}, {difference}"));
        }
    }

    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}
