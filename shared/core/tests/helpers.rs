mod support;

use support::{field, items, json};
use synapse_core::translation::budget::Budget;
use synapse_core::translation::expression::{evaluate, template, unwrap, Contexts, Lookup};
use synapse_core::translation::json::{Json, Object};
use synapse_core::translation::matrix::matrices;
use synapse_core::translation::shell::{quote, variable, words, Value};
use synapse_core::translation::unsupported::Result;
use synapse_core::translation::yaml;

fn contexts() -> Contexts {
    let helpers = json("helpers.json");
    let values = field(&helpers, "contexts").expect("contexts");
    let mut contexts = Contexts::new(&Budget::new("workflow"));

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
            failures.push(format!(
                "{}\n  expected {}\n  actual   {}",
                text.stringify(0),
                expected.stringify(0),
                actual.stringify(0)
            ));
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

        attempt(
            matrices(&value, &Budget::new("workflow")).map(|rows| rows.into_iter().map(Json::Object).collect::<Vec<_>>().into()),
        )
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

#[test]
fn refuses_keys_and_aliases_that_multiply() {
    let keys = |count: usize| format!("{}a: 1{}", "{".repeat(count), "}: 1".repeat(count));
    let empty = format!("a: &x []\nb: [{}]", vec!["*x"; 100].join(", "));
    let chain: String =
        (1..5).map(|index| format!("b{index}: &b{index} {}*b{}{}\n", "[".repeat(60), index - 1, "]".repeat(60))).collect();

    assert!(yaml::parse(&keys(3)).is_ok());
    assert!(yaml::parse(&keys(60)).is_err());
    assert!(yaml::parse(&empty).is_err());
    assert!(yaml::parse(&format!("b0: &b0 [x]\n{chain}")).is_err());
}

#[test]
fn keeps_numeric_keys_first_and_in_order() {
    let value = yaml::parse("{b: 1, 10: 1, 2: 1, a: 1, 01x: 1, 2.5: 1}").expect("a map");

    assert_eq!(value.stringify(0), r#"{"2":1,"10":1,"b":1,"a":1,"01x":1,"2.5":1}"#);
    assert!(yaml::parse("{1: a, \"1\": b}").is_ok());
    assert!(yaml::parse("{1: a, \"1\": b, 1: c}").is_err());
}

#[test]
fn finds_expressions_beside_quotes() {
    let value = |text: &str| attempt(template(text, &contexts(), &[])).stringify(0);

    assert_eq!(value("a${{ '}}' }}b${{ 1 }}"), r#"{"value":"\"a}}b1\""}"#);
    assert_eq!(value("${{'${{1}}'${{'${{2}}'"), r#"{"value":"\"${{'1'${{'2'\""}"#);
    assert_eq!(value("${{ ' ${{1}}"), r#"{"value":"\"${{ ' 1\""}"#);
}
