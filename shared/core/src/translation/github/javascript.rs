use super::inputs::settings;
use super::translator::Translator;
use super::types::{Build, Step};
use super::uses::Action;
use crate::translation::expression::{condition, evaluate, unwrap};
use crate::translation::json::{number_text, Json};
use crate::translation::shell::quote;
use crate::translation::unsupported::Result;

pub fn run_javascript(translator: &mut Translator, step: &Step, build: &mut Build, action: &Action, version: f64) -> Result<()> {
    let Action {
        runs,
        base,
        fetch,
        inner,
        ..
    } = action;

    build.count += 1;

    let number = build.count;
    let version = number_text(version);
    let options = settings(action).join(" ");

    let call = |file: &Json| {
        let file = file.string();
        let file = quote(file.strip_prefix("./").unwrap_or(&file));
        let mut lines = vec!["(".to_string()];

        lines.extend_from_slice(&step.exported);
        lines.push(format!("export GITHUB_ACTION_PATH={base}"));
        lines.push(format!("cd \"$GITHUB_WORKSPACE\" && sy_javascript {number} {base}/{file} {options}"));
        lines.push(")".into());
        lines.push("sy_rc=$?".into());

        lines
    };

    let given = |name: &str| runs.get(name).filter(|value| value.truthy());
    let mut lines = vec![format!("{{ {fetch} && sy_runtime {version}; }} || sy_rc=$?")];

    for file in [given("pre"), given("main")].into_iter().flatten() {
        lines.push("if [ \"$sy_rc\" = 0 ]; then".into());
        lines.extend(call(file));
        lines.push(format!("sy_state {number}"));
        lines.push("fi".into());
    }

    translator.sources.insert(format!("Node.js {version}, from nodejs.org"));
    step.settle(build, lines);
    build.open.set(true);

    let Some(file) = given("post") else {
        return Ok(());
    };

    let post = match given("post-if") {
        Some(text) => evaluate(unwrap(&text.string()), inner, step.functions)?,
        None => true.into(),
    };

    let mut posts = vec![
        format!("if [ -d \"$sy_root/p/{number}\" ] && {}; then", condition(&post)),
        format!("sy_begin {}", quote(&format!("Post {}", step.title))),
    ];

    posts.extend(call(file));
    posts.extend(["sy_end \"$sy_rc\" \"\" 0".to_string(), "fi".to_string()]);
    build.posts.splice(0..0, posts);

    Ok(())
}
