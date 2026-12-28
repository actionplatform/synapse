use std::collections::HashMap;

use synapse_core::translation::{translate_github, translate_jenkins, Options, Read, Translation};

const FILES: [&str; 8] = [
    "a0/action.yml",
    "a1/action.yml",
    "a2/action.yml",
    "a3/action.yml",
    "a4/action.yml",
    "a5/action.yml",
    "a6/action.yml",
    "a7/action.yml",
];

fn options(read: Read<'_>) -> Options<'_> {
    Options {
        repository: "acme/app".into(),
        reference: "main".into(),
        inputs: HashMap::new(),
        read,
    }
}

fn github(text: &str) -> Translation {
    translate_github(text, &options(&|_, _, _| Ok(None)))
}

fn jenkins(text: &str) -> Translation {
    translate_jenkins(&format!("pipeline {{ agent any\n {text} }}"), &options(&|_, _, _| Ok(None)))
}

fn job(steps: &str) -> String {
    format!("on: push\njobs:\n  a:\n    runs-on: x\n    steps:\n{steps}\n")
}

fn script(expression: &str) -> String {
    job(&format!("      - run: \"${{{{ {expression} }}}}\""))
}

fn problem(translation: &Translation) -> &str {
    translation.problem.as_ref().map_or("", |problem| &problem.message)
}

#[test]
fn refuses_expressions_that_grow_without_end() {
    let calls = format!("{}'aaaa'{}", "format('{0}{0}', ".repeat(45), ")".repeat(45));
    let choices = format!("{}github.sha{}", "format('{0}', ".repeat(45), " && 'a')".repeat(45));
    let texts = format!("{}'\\\\'{}", "toJSON(".repeat(45), ")".repeat(45));
    let pieces = format!("format('{}', '{}')", "{0}".repeat(20_000), "a".repeat(20_000));

    for expression in [calls, choices, texts, pieces] {
        assert_eq!(problem(&github(&script(&expression))), "the workflow is too large");
    }
}

#[test]
fn refuses_actions_that_multiply() {
    let action = format!("runs:\n  using: composite\n  steps:\n{}", "    - uses: ./x\n".repeat(20));
    let read = |_: &str, _: &str, _: &str| Ok(Some(action.clone()));

    assert_eq!(problem(&translate_github(&job("      - uses: ./x"), &options(&read))), "the workflow is too large");
}

#[test]
fn reads_each_file_once() {
    let count = std::cell::Cell::new(0);

    let read = |_: &str, _: &str, _: &str| {
        count.set(count.get() + 1);

        Ok(Some("runs:\n  using: composite\n  steps:\n    - {run: x, shell: bash}\n".to_string()))
    };

    assert_eq!(problem(&translate_github(&job(&"      - uses: ./x\n".repeat(50)), &options(&read))), "");
    assert_eq!(count.get(), 1);
}

#[test]
fn survives_outputs_nested_in_long_expressions() {
    let long = format!("steps.s.outputs.o{}", " || 'a'".repeat(490));

    let read = |_: &str, _: &str, path: &str| {
        let next = FILES.iter().position(|file| *file == path).map_or(8, |index| index + 1);
        let inner = if next == 8 { "{id: s, run: x, shell: bash}".to_string() } else { format!("{{id: s, uses: ./a{next}}}") };

        Ok(Some(format!(
            "outputs:\n  o:\n    value: \"${{{{ {long} }}}}\"\nruns:\n  using: composite\n  steps:\n    - {inner}\n"
        )))
    };

    let steps = format!("      - {{id: s, uses: ./a0}}\n      - run: \"${{{{ {long} }}}}\"");
    let translation = translate_github(&job(&steps), &options(&read));

    assert!(translation.plan.notes.iter().any(|note| note.message.contains("the expressions are nested too deep")));
}

#[test]
fn refuses_large_products() {
    let numbers = vec!["1"; 256].join(",");
    let matrix = format!("{{a: ['{}'], b: [{numbers}], c: [{numbers}]}}", "x".repeat(20_000));
    let text = job("      - run: x").replace("    steps:", &format!("    strategy:\n      matrix: {matrix}\n    steps:"));
    let stages = "stage('x') { agent any\n steps { sh 'x' } }\n".repeat(5_000);

    assert_eq!(problem(&github(&text)), "the workflow is too large");
    assert_eq!(problem(&jenkins(&format!("stages {{ {stages} }}"))), "the pipeline is too large");
}

#[test]
fn matches_branches_with_stars() {
    let kept = |pattern: &str| {
        let text = format!("stages {{ stage('x') {{ when {{ branch '{pattern}' }}\n steps {{ sh 'x' }} }} }}");
        let translation = jenkins(&text);

        translation.plan.stages[0].1.command.contains("sy_begin 'Stage x'")
    };

    for pattern in ["main", "*", "m*", "*n", "m*n", "m*i*", "**a**", "main*"] {
        assert!(kept(pattern), "{pattern}");
    }

    for pattern in ["", "mai", "m*x", "main*n", "*x*", "ma*ain", "m.in"] {
        assert!(!kept(pattern), "{pattern}");
    }
}
