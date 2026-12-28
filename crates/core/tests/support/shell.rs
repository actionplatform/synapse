use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use regex::Regex;
use synapse_core::translation::plan::Level;
use synapse_core::translation::{detect, translate_github, translate_jenkins, Format, Note, Options, Read, Stage, Translation};

const CHUNK: usize = 16_000;

pub fn fixture(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dashboard").join(path)
}

pub fn read_fixture(repository: &str, _: &str, path: &str) -> Result<Option<String>, String> {
    Ok(fs::read_to_string(fixture(&format!("pipelines/{repository}/{path}"))).ok())
}

pub fn options<'a>(repository: &str, read: Read<'a>) -> Options<'a> {
    Options {
        repository: repository.into(),
        reference: String::new(),
        inputs: HashMap::new(),
        read,
    }
}

pub fn translate(text: &str, options: &Options) -> Translation {
    match detect(text) {
        Format::Github => translate_github(text, options),
        Format::Jenkins => translate_jenkins(text, options),
        Format::Synapse => panic!("the text is in the format of Synapse"),
    }
}

pub fn plan(text: &str) -> Translation {
    translate(text, &options("", &read_fixture))
}

pub fn stage<'a>(translation: &'a Translation, name: &str) -> &'a Stage {
    let found = translation.plan.stages.iter().find(|(item, _)| item == name);

    &found.unwrap_or_else(|| panic!("no stage {name}")).1
}

pub fn gaps(notes: &[Note]) -> Vec<&str> {
    notes.iter().filter(|note| note.level == Level::Gap).map(|note| note.message.as_str()).collect()
}

pub fn found(log: &str, pattern: &str) -> bool {
    Regex::new(pattern).expect("a pattern").is_match(log)
}

#[track_caller]
pub fn expect(log: &str, patterns: &[&str]) {
    for pattern in patterns {
        assert!(found(log, pattern), "{pattern} is not in:\n{log}");
    }
}

pub struct Directory(pub PathBuf);

impl Directory {
    pub fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);

        let root = fs::canonicalize(std::env::temp_dir()).expect("a temporary directory");
        let name = format!("synapse-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = root.join(name);

        fs::create_dir(&path).expect("a new directory");

        Directory(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Run {
    pub status: Option<i32>,
    pub log: String,
}

fn split(script: &str) -> (String, Vec<(String, String)>) {
    let letters: Vec<char> = script.chars().collect();

    if letters.len() <= CHUNK {
        return (script.to_string(), Vec::new());
    }

    let parts: Vec<(String, String)> = letters
        .chunks(CHUNK)
        .enumerate()
        .map(|(index, chunk)| (format!("SYNAPSE_SCRIPT_{}", index + 1), chunk.iter().collect::<String>().replace('\\', "\x01")))
        .collect();

    let values: String = parts.iter().map(|(name, _)| format!("${name}")).collect();
    let names: Vec<&str> = parts.iter().map(|(name, _)| name.as_str()).collect();
    let command = format!(r#"sy_script=$(printf %s "{values}" | tr '\001' '\\'); unset {}; eval "$sy_script""#, names.join(" "));

    (command, parts)
}

fn shell() -> Command {
    let Ok(program) = std::env::var("SYNAPSE_SH") else {
        return Command::new("sh");
    };

    let mut command = Command::new(program);

    command.arg("sh");

    command
}

pub fn execute_script(script: &str, env: &[(String, String)]) -> Run {
    let directory = Directory::new();
    let (command, parts) = split(script);

    let Output { status, stdout, .. } = shell()
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(directory.path())
        .envs(parts)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .output()
        .expect("sh runs");

    Run {
        status: status.code(),
        log: String::from_utf8_lossy(&stdout).replace("\r\n", "\n"),
    }
}

pub fn execute(stage: &Stage) -> Run {
    execute_script(&stage.command, &[])
}

#[track_caller]
pub fn run_with(text: &str, options: &Options) -> Run {
    let translation = translate(text, options);

    if let Some(problem) = &translation.problem {
        panic!("{}", problem.message);
    }

    execute(&translation.plan.stages[0].1)
}

#[track_caller]
pub fn run(text: &str) -> Run {
    run_with(text, &options("", &read_fixture))
}
