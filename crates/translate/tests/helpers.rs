mod support;

use support::{field, items, json};
use synapse_translate::expression::{evaluate, template, unwrap, Contexts, Lookup};
use synapse_translate::json::{Json, Object};
use synapse_translate::matrix::matrices;
use synapse_translate::shell::{quote, variable, words, Value};
use synapse_translate::unsupported::Result;
use synapse_translate::yaml;

fn contexts() -> Contexts {
    let helpers = json("helpers.json");
    let values = field(&helpers, "contexts").expect("contexts");
    let mut contexts = Contexts::new();

    for name in ["github", "matrix", "env"] {
        contexts.insert(name, field(values, name).expect("a context").clone().into());
    }

    contexts.insert("run", Lookup::new(|name| Ok(variable(name).into())).into());

    contexts
}

fn object<const N: usize>(fields: [(&str, String); N]) -> Json {
    fields.into_iter().map(|(name, value)| (name, value.into())).collect::<Object>().into()
}

fn attempt(result: Result<Value>) -> Json {
    match result {
        Ok(Value::Json(value)) => object([("value", value.stringify(0))]),
        Ok(Value::Dynamic(value)) => object([("word", value.word), ("test", value.test)]),
        Err(failure) => object([("error", failure.message().to_string())]),
    }
}

fn check(name: &str, action: impl Fn(&str) -> Json) {
    let expected = json("expected/helpers.json");
    let mut failures = Vec::new();

    for case in items(field(&expected, name).expect("a section")) {
        let [text, expected] = items(case) else {
            panic!("not a pair");
        };

        let actual = action(&text.string());

        if actual.stringify(0) != expected.stringify(0) {
            failures.push(format!("{}\n  expected {}\n  actual   {}", text.stringify(0), expected.stringify(0), actual.stringify(0)));
        }
    }

    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn evaluates_expressions() {
    check("expressions", |text| attempt(evaluate(text, &contexts(), &[])));
}

#[test]
fn fills_templates() {
    check("templates", |text| attempt(template(text, &contexts(), &[])));
    check("unwraps", |text| unwrap(text).into());
}

#[test]
fn quotes_and_splits_words() {
    check("quotes", |text| quote(text).into());
    check("words", |text| words(text).into_iter().map(Json::from).collect::<Vec<_>>().into());
}

#[test]
fn expands_matrices() {
    check("matrices", |text| {
        let value = Json::parse(text).expect("a matrix");

        attempt(matrices(&value).map(|rows| rows.into_iter().map(Json::Object).collect::<Vec<_>>().into()))
    });
}

#[test]
fn reads_yaml() {
    check("yaml", |text| match yaml::parse(text) {
        Ok(value) => attempt(Ok(value.into())),
        Err(_) => object([("error", "unreadable".to_string())]),
    });
}

#[test]
fn refuses_endless_nesting() {
    let deep = [
        "(".repeat(100_000),
        "!".repeat(100_000),
        "a[".repeat(100_000),
        "f(".repeat(100_000),
        "1||".repeat(100_000),
        format!("1{}", ".a".repeat(100_000)),
    ];

    for text in deep {
        assert!(evaluate(&text, &contexts(), &[]).is_err());
    }

    let long = format!("matrix{}", ".a".repeat(499));

    assert!(evaluate(&long, &contexts(), &[]).is_ok());
    assert!(evaluate(&format!("{}1", "0||".repeat(499)), &contexts(), &[]).is_ok());
    assert!(evaluate(&format!("{}1{}", "(".repeat(49), ")".repeat(49)), &contexts(), &[]).is_ok());
    assert!(yaml::parse(&"[".repeat(100_000)).is_err());
}

#[test]
fn refuses_too_many_aliases() {
    let list = |count: usize| format!("a: &x 1\nb: [{}]", vec!["*x"; count].join(", "));

    assert!(yaml::parse(&list(99)).is_ok());
    assert!(yaml::parse(&list(100)).is_err());
}
