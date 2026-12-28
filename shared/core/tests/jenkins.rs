mod support;

use std::collections::HashMap;

use support::{field, items, json};
use synapse_core::translation::json::{Json, Object};
use synapse_core::translation::{detect, translate_jenkins, Options, Translation};

fn translate(text: &str) -> Translation {
    let source = if text.starts_with("pipeline") {
        text.to_string()
    } else {
        format!("pipeline {{\n  agent any\n  stages {{\n    stage('A') {{\n      {text}\n    }}\n  }}\n}}\n")
    };

    let options = Options {
        repository: String::new(),
        reference: "refs/heads/release/1.2".into(),
        inputs: HashMap::from([("GIVEN".to_string(), "from input".to_string())]),
        read: &|_, _, _| Ok(None),
    };

    translate_jenkins(&source, &options)
}

fn steps(text: &str) -> Translation {
    translate(&format!("steps {{ {text} }}"))
}

fn stage(entry: &Json) -> Json {
    let [name, stage] = items(entry) else {
        panic!("not a stage");
    };

    let mut short: Object = [("name", name.clone())].into_iter().collect();

    for name in ["needs", "runsOn", "image", "timeoutSecs", "when"] {
        short.insert(name, field(stage, name).expect("a field").clone());
    }

    let command = field(stage, "command").expect("a command").string();
    let start = command.find("export WORKSPACE=").expect("a preamble");

    short.insert("command", command[start..].into());

    short.into()
}

fn rendered(translation: &Translation) -> Json {
    let value = Json::parse(&serde_json::to_string(translation).expect("JSON")).expect("JSON");
    let plan = field(&value, "plan").expect("a plan");
    let part = |name: &str| field(plan, name).expect("a field");
    let note = |note: &Json| {
        format!("{}: {}", field(note, "level").expect("a level").string(), field(note, "message").expect("a message").string())
    };

    let short: Object = [
        ("stages", items(part("stages")).iter().map(stage).collect::<Vec<_>>().into()),
        ("notes", items(part("notes")).iter().map(|item| note(item).into()).collect::<Vec<Json>>().into()),
        ("checkout", part("checkout").clone()),
        ("problem", field(&value, "problem").expect("a problem").clone()),
    ]
    .into_iter()
    .collect();

    short.into()
}

fn check(name: &str, action: impl Fn(&str) -> Json) {
    let mut failures = Vec::new();

    for case in items(&json(&format!("expected/{name}.json"))) {
        let [text, expected] = items(case) else {
            panic!("not a pair");
        };

        let (expected, actual) = (expected.stringify(0), action(&text.string()).stringify(0));

        if actual != expected {
            failures.push(format!("{}\n  expected {expected}\n  actual   {actual}", text.stringify(0)));
        }
    }

    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn problem(translation: &Translation) -> &str {
    translation.problem.as_ref().map_or("", |problem| &problem.message)
}

#[test]
fn matches_the_reference_on_snippets() {
    check("snippets", |text| rendered(&translate(text)));
}

#[test]
fn tells_the_formats_apart() {
    check("formats", |text| Json::parse(&serde_json::to_string(&detect(text)).expect("JSON")).expect("JSON"));
}

#[test]
fn refuses_endless_nesting() {
    let many = 100_000;

    let deep = [
        "(".repeat(many),
        "[".repeat(many),
        "!".repeat(many),
        "f(".repeat(many),
        "1 + ".repeat(many),
        "1 ? ".repeat(many),
        "1 ?: ".repeat(many),
        format!("x{}", ".a".repeat(many)),
        format!("x{}", "(1)".repeat(many)),
        "\"${".repeat(many),
    ];

    for text in deep {
        assert!(!problem(&steps(&format!("echo {text}"))).is_empty());
    }

    for text in ["dir('x') { ", "if (x) ", "if (x) { } else ", "script { "] {
        assert!(!problem(&steps(&text.repeat(many))).is_empty());
    }

    assert!(!problem(&translate(&"stages { stage('B') { ".repeat(many))).is_empty());
}

#[test]
fn accepts_reasonable_nesting() {
    let sum = format!("echo {}1", "1 + ".repeat(499));
    let parentheses = format!("echo {}1{}", "(".repeat(49), ")".repeat(49));
    let blocks = format!("{}sh 'x'{}", "dir('x') { ".repeat(40), " }".repeat(40));
    let methods = format!("{}echo 'x'{}{}", "dir('x') { ".repeat(45), ".trim()".repeat(28), " }".repeat(45));
    let lists = format!("{}echo {}{}{}", "dir('x') { ".repeat(45), "[".repeat(49), "]".repeat(49), " }".repeat(45));
    let stages = format!("{}steps {{ sh 'x' }}{}", "stages { stage('B') { ".repeat(20), " } }".repeat(20));

    for translation in [steps(&sum), steps(&parentheses), steps(&blocks), steps(&methods), steps(&lists), translate(&stages)] {
        assert_eq!(problem(&translation), "");
        assert!(translation.plan.notes.iter().all(|note| !note.message.contains("nested")));
    }
}

#[test]
fn refuses_values_that_grow_without_end() {
    let text = format!("script {{ x = 'x'\n{} }}", "x = \"${x}${x}\"\n".repeat(60));
    let lists = format!("script {{ x = []\n{} }}", "x = [x]\n".repeat(100_000));
    let choices = format!("echo {}1{}", "(".repeat(48), " ?: 2)".repeat(48));

    assert_eq!(problem(&steps(&text)), "the pipeline is too large");
    assert_eq!(problem(&steps(&lists)), "the lists are nested too deep");
    assert_eq!(problem(&steps(&choices)), "the pipeline is too large");
}
