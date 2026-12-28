use std::collections::HashSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Captures;

use crate::translation::json::Json;
use crate::translation::text::{is_word, trim};

const PRELUDE: &str = include_str!("prelude.sh");
const VALUE_WORK: usize = 64;

pattern!(IDENTIFIER, r"^[A-Za-z_][0-9A-Za-z_]*$");
pattern!(NAME, r"(?-u:\b)sy_[0-9A-Za-z_]+");
pattern!(WORD, r#"(?:[^"'"#, space!(), r#"]+|"(?:\\[^\n\r\x{2028}\x{2029}]|[^"\\])*"|'[^']*')+"#);
pattern!(QUOTED, r#""((?:\\[^\n\r\x{2028}\x{2029}]|[^"\\])*)"|'([^']*)'"#);
pattern!(ESCAPED, r"\\([^\n\r\x{2028}\x{2029}])");

static FUNCTIONS: LazyLock<Vec<(&str, &str)>> = LazyLock::new(functions);

#[derive(Clone, Debug)]
pub struct Dynamic {
    pub word: String,
    pub test: String,
}

impl Dynamic {
    pub fn new(word: impl Into<String>) -> Self {
        let word = word.into();
        let test = format!("[ -n {word} ]");

        Dynamic { word, test }
    }

    pub fn tested(word: impl Into<String>, test: impl Into<String>) -> Self {
        Dynamic {
            word: word.into(),
            test: test.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Json(Json),
    Dynamic(Dynamic),
}

pub type Values = IndexMap<String, Value>;

pub fn size_of(values: &Values) -> usize {
    values.iter().map(|(name, value)| name.len() + value.size()).sum()
}

impl<T: Into<Json>> From<T> for Value {
    fn from(value: T) -> Self {
        Value::Json(value.into())
    }
}

impl From<Dynamic> for Value {
    fn from(value: Dynamic) -> Self {
        Value::Dynamic(value)
    }
}

impl Value {
    pub fn word(&self) -> String {
        match self {
            Value::Json(value) => quote(&value.string()),
            Value::Dynamic(value) => value.word.clone(),
        }
    }

    pub fn size(&self) -> usize {
        let size = match self {
            Value::Json(value) => value.size(),
            Value::Dynamic(value) => value.word.len() + value.test.len(),
        };

        size + VALUE_WORK
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Json(Json::Null))
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Json(value) => value.truthy(),
            Value::Dynamic(_) => true,
        }
    }
}

pub fn is_identifier(name: &str) -> bool {
    IDENTIFIER.is_match(name)
}

pub fn variable(name: &str) -> Value {
    Dynamic::new(format!("\"${{{name}-}}\"")).into()
}

pub fn quote(text: &str) -> String {
    if text.is_empty() {
        return "''".to_string();
    }

    let mut out = String::new();
    let mut rest = text;

    while let Some(first) = rest.chars().next() {
        let end = rest.find(|letter: char| letter.is_ascii() != first.is_ascii()).unwrap_or(rest.len());
        let (part, next) = rest.split_at(end);

        if first.is_ascii() {
            out.push_str(&format!("'{}'", part.replace('\'', "'\\''")));
        } else {
            let octal: String = part.bytes().map(|byte| format!("\\{byte:03o}")).collect();

            out.push_str(&format!("\"$(printf '{octal}')\""));
        }

        rest = next;
    }

    out
}

pub fn quote_all(items: &[String]) -> Vec<String> {
    items.iter().map(|item| quote(item)).collect()
}

pub fn concat(parts: Vec<Value>) -> Value {
    let mut merged: Vec<Value> = Vec::new();
    let dynamic = parts.iter().any(|part| matches!(part, Value::Dynamic(_)));

    for part in parts {
        match (part, merged.last_mut()) {
            (Value::Json(part), Some(Value::Json(Json::String(last)))) => last.push_str(&part.string()),
            (Value::Json(part), _) => {
                let text = part.string();

                if !text.is_empty() {
                    merged.push(text.into());
                }
            }
            (part, _) => merged.push(part),
        }
    }

    if dynamic {
        Dynamic::new(merged.iter().map(Value::word).collect::<String>()).into()
    } else {
        merged.pop().unwrap_or_else(|| "".into())
    }
}

pub fn words(text: &str) -> Vec<String> {
    let unquote = |found: &Captures| match found.get(2) {
        Some(single) => single.as_str().to_string(),
        None => ESCAPED.replace_all(&found[1], "$1").into_owned(),
    };

    WORD.find_iter(text).map(|item| QUOTED.replace_all(item.as_str(), unquote).into_owned()).collect()
}

fn function_name(text: &str) -> Option<&str> {
    let end = text.find(|letter| !is_word(letter))?;

    (end > 3 && text.starts_with("sy_") && text[end..].starts_with("()")).then(|| &text[..end])
}

fn functions() -> Vec<(&'static str, &'static str)> {
    let mut found = Vec::new();
    let mut start = 0;

    for (index, _) in PRELUDE.match_indices("\n\n") {
        if function_name(&PRELUDE[index + 2..]).is_some() {
            found.push(&PRELUDE[start..index]);
            start = index + 2;
        }
    }

    found.push(&PRELUDE[start..]);

    found.into_iter().map(trim).map(|body| (function_name(body).expect("a function"), body)).collect()
}

fn needed(text: &str) -> Vec<String> {
    let mut found = HashSet::new();
    let mut queue = vec![text];

    while let Some(text) = queue.pop() {
        for name in NAME.find_iter(text) {
            let Some((name, body)) = FUNCTIONS.iter().find(|(item, _)| *item == name.as_str()) else {
                continue;
            };

            if found.insert(*name) {
                queue.push(body);
            }
        }
    }

    FUNCTIONS.iter().filter(|(name, _)| found.contains(name)).map(|(_, body)| body.replace("\n\n", "\n")).collect()
}

pub struct Program<'a> {
    pub directory: &'a str,
    pub image: bool,
    pub body: Vec<String>,
    pub finish: Vec<String>,
}

const START: [&str; 5] = [
    r"sy_cr=$(printf '\r')",
    "sy_nl='\n'",
    "sy_home=${HOME:-$sy_root/h} sy_run=synapse-$$-$(date +%s)",
    "sy_tools=${SYNAPSE_TOOLS:-$sy_home/.synapse/tools}",
    "case $(uname -s) in Linux) RUNNER_OS=Linux ;; Darwin) RUNNER_OS=macOS ;; *) RUNNER_OS=Windows ;; esac",
];

const PROCESSOR: &str =
    "case $(uname -m) in aarch64 | arm64) RUNNER_ARCH=ARM64 ;; i?86) RUNNER_ARCH=X86 ;; *) RUNNER_ARCH=X64 ;; esac";

const PLACES: [&str; 6] = [
    "RUNNER_TEMP=$sy_root/t RUNNER_TOOL_CACHE=$sy_root/c",
    r#"mkdir -p "$GITHUB_WORKSPACE" t c f s p d h/r h/l"#,
    "GITHUB_ENV=$sy_root/f/env GITHUB_PATH=$sy_root/f/path GITHUB_OUTPUT=$sy_root/f/output GITHUB_STATE=$sy_root/f/state GITHUB_STEP_SUMMARY=$sy_root/f/summary",
    r#": > "$GITHUB_STEP_SUMMARY""#,
    "sy_files",
    "export RUNNER_OS RUNNER_ARCH GITHUB_WORKSPACE RUNNER_TEMP RUNNER_TOOL_CACHE GITHUB_ENV GITHUB_PATH GITHUB_OUTPUT GITHUB_STATE GITHUB_STEP_SUMMARY",
];

const HOME: [&str; 4] = [
    r#"[ -d "$sy_home/.docker" ] && export DOCKER_CONFIG="${DOCKER_CONFIG:-$sy_home/.docker}""#,
    r#"[ -d "$sy_home/.rustup" ] && export RUSTUP_HOME="${RUSTUP_HOME:-$sy_home/.rustup}""#,
    "export HOME=$sy_root/h",
    r#"[ "$RUNNER_OS" = Windows ] && export USERPROFILE="$HOME" APPDATA="$HOME/r" LOCALAPPDATA="$HOME/l""#,
];

const GIT: &str = r#"[ -f "$HOME/.gitconfig" ] || printf '[core]\n\tautocrlf = false\n\tlongpaths = true\n[safe]\n\tdirectory = *\n' > "$HOME/.gitconfig""#;
const STOP: &str = r#"docker ps -aq --filter "name=$sy_run-" | xargs docker rm -f > /dev/null 2>&1; "#;
const SUMMARY: &str = r#"[ -s "$GITHUB_STEP_SUMMARY" ] && { sy_begin Summary; cat "$GITHUB_STEP_SUMMARY"; }"#;

pub fn program(
    Program {
        directory,
        image,
        body,
        finish,
    }: Program,
) -> String {
    let mut lines: Vec<String> =
        vec!["set +e".into(), "sy_root=$PWD sy_code=0 sy_stack= sy_names=".into(), format!("sy_image={}", u8::from(image))];

    lines.extend(START.map(String::from));
    lines.push(PROCESSOR.into());
    lines.push(format!("GITHUB_WORKSPACE=$sy_root/{}", quote(directory)));
    lines.extend(PLACES.map(String::from));

    if !image {
        lines.extend(HOME.map(String::from));
    }

    lines.push(GIT.into());
    lines.extend(body);

    let text = lines.join("\n");
    let stop = if text.contains("sy_service ") { STOP } else { "" };
    let trap = format!(r#"trap '{stop}chmod -R u+w "$sy_root/h" 2>/dev/null' EXIT"#);

    let mut end = vec![SUMMARY.to_string()];

    end.extend(finish);
    end.push(r#"exit "$sy_code""#.into());

    let end = end.join("\n");
    let mut parts = needed(&format!("{text}\n{end}"));

    parts.extend([trap, text, end]);

    parts.join("\n")
}
