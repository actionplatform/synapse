use std::collections::HashMap;

use saphyr_parser::{Event, Parser, Span};
use synapse_protocol::project::valid_cache;
use synapse_protocol::translation::Problem;
use synapse_protocol::workflow::NewStage;
use synapse_protocol::{cpu_millis, MAX_RETRIES, SHELLS};

use crate::translation::json::{Json, Object};
use crate::translation::submit::{labels, DEFAULT_TIMEOUT};
use crate::translation::text::trim;
use crate::translation::unsupported::Failure;
use crate::translation::yaml;

pattern!(NAME, r"^[0-9A-Za-z_-]+$");
pattern!(MEMORY, r"^([0-9]+)\s*([mMgG]?)$");

const KEYS: [&str; 17] = [
    "steps",
    "needs",
    "runs-on",
    "requires",
    "avoid",
    "tolerates",
    "image",
    "shell",
    "memory",
    "cpu",
    "disk",
    "shards",
    "timeout-secs",
    "retries",
    "cache",
    "artifacts",
    "files-from",
];

/// Why a job is refused, and the key to blame when it is not the job as a whole.
struct Refusal {
    key: &'static str,
    message: String,
}

type Checked<T> = Result<T, Refusal>;

fn refuse<T>(key: &'static str, message: String) -> Checked<T> {
    Err(Refusal { key, message })
}

/// Reads the workflow format of Synapse. The stages keep the order of the file.
pub fn stages(text: &str) -> Result<Vec<NewStage>, Problem> {
    let document = yaml::parse(text).map_err(broken)?;

    let jobs = match &document {
        Json::Object(document) => document.get("jobs"),
        _ => None,
    };

    let Some(Json::Object(jobs)) = jobs.filter(|jobs| matches!(jobs, Json::Object(jobs) if !jobs.is_empty())) else {
        return Err(plain("the workflow has no jobs"));
    };

    let mut stages = Vec::new();

    for (name, job) in jobs.iter() {
        let stage = stage(name, job, jobs).map_err(|refusal| {
            let place = locate(text, name, refusal.key);

            Problem {
                message: refusal.message,
                line: place.map(|(line, _)| line),
                column: place.map(|(_, column)| column),
            }
        })?;

        stages.push(stage);
    }

    if cyclic(&stages) {
        return Err(plain("the workflow has a dependency cycle"));
    }

    Ok(stages)
}

fn plain(message: &str) -> Problem {
    Problem {
        message: message.to_string(),
        line: None,
        column: None,
    }
}

fn broken(failure: Failure) -> Problem {
    match failure {
        Failure::Unsupported(message) => plain(&message),
        Failure::Broken {
            message,
            line,
            column,
        } => Problem {
            message,
            line,
            column,
        },
    }
}

fn stage(name: &str, job: &Json, jobs: &Object) -> Checked<NewStage> {
    let empty = Object::default();

    let job = match job {
        Json::Object(job) => job,
        _ => &empty,
    };

    if !NAME.is_match(name) {
        return refuse("", format!("Stage \"{name}\" has an invalid name."));
    }

    if let Some(key) = job.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return refuse("", format!("Stage \"{name}\" has the unknown key \"{key}\"."));
    }

    let command = script(name, job)?;
    let needs = many(job, "needs");

    if let Some(unknown) = needs.iter().find(|need| !jobs.contains(need)) {
        return refuse("needs", format!("Stage \"{name}\" depends on unknown stage \"{unknown}\"."));
    }

    let whole = |key: &'static str, fallback: f64, range: std::ops::RangeInclusive<f64>, fault: String| {
        let number = job.some(key).map_or(fallback, Json::number);

        if number.fract() == 0.0 && range.contains(&number) {
            Ok(number)
        } else {
            refuse(key, format!("Stage \"{name}\" has {fault}."))
        }
    };

    let shards = whole("shards", 1.0, 0.0..=f64::from(u32::MAX), "an invalid number of shards".into())?;
    let most = f64::from(MAX_RETRIES);
    let retries = whole("retries", 0.0, 0.0..=most, format!("invalid retries, use 0 to {MAX_RETRIES}"))? as u32;

    let timeout_secs = whole(
        "timeout-secs",
        DEFAULT_TIMEOUT as f64,
        1.0..=f64::from(u32::MAX),
        "an invalid timeout-secs, use a number of seconds".into(),
    )?;

    let Ok(cpu_millis) = cpu_millis(job.some("cpu").map_or(0.0, Json::number)) else {
        return refuse("cpu", format!("Stage \"{name}\" has an invalid cpu, use a number such as 0.5 or 2."));
    };

    let image = match job.some("image") {
        None => None,
        Some(Json::String(image)) => Some(image.clone()).filter(|image| !image.is_empty()),
        Some(_) => return refuse("image", format!("Stage \"{name}\" has an invalid image, use its name between quotes.")),
    };

    let shell = job.some("shell").map(Json::coerced);

    if let Some(shell) = &shell {
        if !SHELLS.contains(&shell.as_str()) {
            return refuse("shell", format!("Stage \"{name}\" has the unknown shell \"{shell}\"."));
        }

        if image.is_some() {
            return refuse("shell", format!("Stage \"{name}\" has an image, so it always runs in sh. Remove its shell."));
        }
    }

    let cache = job.some("cache").map(Json::coerced);

    if let Some(cache) = cache.as_ref().filter(|cache| !valid_cache(cache)) {
        return refuse("cache", format!("Stage \"{name}\" has the invalid cache name \"{cache}\"."));
    }

    Ok(NewStage {
        name: name.to_string(),
        needs,
        shards: (shards as u32).max(1),
        command,
        runs_on: labels(many(job, "runs-on"), image.is_some(), shell.as_deref()),
        requires: many(job, "requires"),
        avoid: many(job, "avoid"),
        tolerates: many(job, "tolerates"),
        image,
        shell,
        memory_mb: job.some("memory").map_or(Ok(0), |memory| megabytes("memory", &memory.coerced()))?,
        disk_mb: job.some("disk").map_or(Ok(0), |disk| megabytes("disk", &disk.coerced()))?,
        cpu_millis,
        timeout_secs: timeout_secs as u64,
        retries: (retries > 0).then_some(retries),
        cache,
        artifacts: many(job, "artifacts"),
        files_from: many(job, "files-from"),
        ..NewStage::default()
    })
}

fn script(name: &str, job: &Object) -> Checked<String> {
    let steps: &[Json] = match job.some("steps") {
        None => &[],
        Some(Json::Array(steps)) => steps,
        Some(_) => return refuse("steps", format!("Stage \"{name}\" has invalid steps, use a list.")),
    };

    let mut lines = Vec::new();

    for step in steps {
        let Json::Object(step) = step else {
            return refuse("steps", format!("Stage \"{name}\" has an invalid step, use \"- run: command\"."));
        };

        if let Some(key) = step.keys().find(|key| *key != "run") {
            return refuse("steps", format!("Stage \"{name}\" has the unknown key \"{key}\"."));
        }

        let run = step.some("run").map(Json::coerced).unwrap_or_default();

        lines.extend(run.split('\n').map(trim).filter(|line| !line.is_empty()).map(str::to_string));
    }

    if lines.is_empty() {
        return refuse("", format!("Stage \"{name}\" has no steps."));
    }

    Ok(lines.join(" && "))
}

fn many(job: &Object, key: &str) -> Vec<String> {
    match job.some(key) {
        None => Vec::new(),
        Some(Json::Array(items)) => items.iter().map(Json::coerced).collect(),
        Some(item) => vec![item.coerced()],
    }
}

fn megabytes(key: &'static str, text: &str) -> Checked<u64> {
    let read = || {
        let found = MEMORY.captures(trim(text))?;
        let factor = if found[2].eq_ignore_ascii_case("g") { 1024 } else { 1 };

        found[1].parse::<u64>().ok()?.checked_mul(factor)
    };

    read().ok_or_else(|| Refusal {
        key,
        message: format!("invalid {key} \"{text}\", use 512m or 8g"),
    })
}

fn cyclic(stages: &[NewStage]) -> bool {
    let mut waiting: HashMap<&str, usize> = HashMap::new();
    let mut after: HashMap<&str, Vec<&str>> = HashMap::new();

    for stage in stages {
        waiting.insert(&stage.name, stage.needs.len());

        for need in &stage.needs {
            after.entry(need).or_default().push(&stage.name);
        }
    }

    let mut free: Vec<&str> = stages.iter().filter(|stage| stage.needs.is_empty()).map(|stage| stage.name.as_str()).collect();
    let mut resolved = 0;

    while let Some(name) = free.pop() {
        resolved += 1;

        for next in after.remove(name).unwrap_or_default() {
            let left = waiting.get_mut(next).expect("a known stage");

            *left -= 1;

            if *left == 0 {
                free.push(next);
            }
        }
    }

    resolved < stages.len()
}

/// The line and the column of a key of a job: of its value, or of the name of the job without a key.
fn locate(text: &str, job: &str, key: &str) -> Option<(usize, usize)> {
    let mut path: Vec<Option<String>> = Vec::new();
    let mut lists = 0;
    let place = |span: &Span| (span.start.line(), span.start.col() + 1);
    let is = |level: &Option<String>, name: &str| level.as_deref() == Some(name);
    let mut found = None;

    for event in Parser::new_from_str(text.strip_prefix('\u{feff}').unwrap_or(text)) {
        let (event, span) = event.ok()?;

        let name = match &event {
            Event::Scalar(value, ..) => Some(value.to_string()),
            Event::Alias(_) => Some(String::new()),
            Event::MappingStart(..) | Event::SequenceStart(..) => None,
            Event::MappingEnd => {
                path.pop();
                close(&mut path, lists);

                continue;
            }
            Event::SequenceEnd => {
                lists -= 1;
                close(&mut path, lists);

                continue;
            }
            _ => continue,
        };

        if lists == 0 {
            match path.as_slice() {
                [jobs, None] if is(jobs, "jobs") && name.as_deref() == Some(job) => found = Some(place(&span)),
                [jobs, owner, field] if is(jobs, "jobs") && is(owner, job) && !key.is_empty() && is(field, key) => {
                    return Some(place(&span));
                }
                _ => {}
            }
        }

        match event {
            Event::MappingStart(..) => path.push(None),
            Event::SequenceStart(..) => lists += 1,
            _ if lists == 0 => match path.last_mut() {
                Some(level @ None) => *level = name,
                Some(level) => *level = None,
                None => {}
            },
            _ => {}
        }
    }

    found
}

fn close(path: &mut [Option<String>], lists: usize) {
    if lists > 0 {
        return;
    }

    if let Some(level) = path.last_mut() {
        *level = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<NewStage> {
        stages(text).unwrap_or_else(|problem| panic!("{problem}"))
    }

    fn fault(text: &str) -> String {
        stages(text).expect_err("a problem").to_string()
    }

    fn job(body: &str) -> String {
        format!("jobs:\n  a:\n{body}    steps:\n      - run: ls\n")
    }

    #[test]
    fn joins_steps_into_one_script() {
        let text = "jobs:\n  a:\n    steps:\n      - run: echo 1\n      - run: |\n          echo 2\n          echo 3\n";

        assert_eq!(read(text)[0].command, "echo 1 && echo 2 && echo 3");
    }

    #[test]
    fn reads_every_key_of_a_job() {
        let text = "jobs:\n  z:\n    image: alpine\n    memory: 1g\n    cpu: 1.5\n    disk: 20g\n    shards: 3\n    retries: 2\n    cache: rust\n    artifacts: dist/*\n    runs-on: [linux, docker]\n    requires: [go, git]\n    avoid: [on-battery, node:old]\n    tolerates: gpu\n    timeout-secs: 60\n    steps:\n      - run: ls\n  b:\n    needs: z\n    files-from: z\n    shell: cmd\n    steps:\n      - run: dir\n";
        let found = read(text);
        let (first, second) = (&found[0], &found[1]);

        assert_eq!((first.name.as_str(), first.shards, first.memory_mb, first.cpu_millis), ("z", 3, 1024, 1500));
        assert_eq!(first.disk_mb, 20 << 10);
        assert_eq!((first.retries, first.timeout_secs, first.cache.as_deref()), (Some(2), 60, Some("rust")));
        assert_eq!((first.runs_on.as_slice(), first.requires.len()), (["linux", "docker"].map(String::from).as_slice(), 2));
        assert_eq!((first.avoid.len(), first.tolerates.as_slice()), (2, ["gpu".to_string()].as_slice()));
        assert_eq!(first.artifacts, ["dist/*"]);
        assert_eq!(
            (second.needs.as_slice(), second.files_from.as_slice()),
            (["z".to_string()].as_slice(), ["z".to_string()].as_slice())
        );
        assert_eq!(
            (second.runs_on.as_slice(), second.retries, second.timeout_secs),
            (["windows".to_string()].as_slice(), None, 3600)
        );
    }

    #[test]
    fn says_where_the_problem_is() {
        let text = "jobs:\n  a:\n    needs: b\n    steps:\n      - run: ls\n";
        assert_eq!(fault(text), "line 3, column 12: Stage \"a\" depends on unknown stage \"b\".");

        let text = "x: [{jobs: {b: 1}}]\njobs:\n  b:\n    steps: [{run: a}]\n  a:\n    image: x\n";
        assert_eq!(fault(text), "line 5, column 3: Stage \"a\" has no steps.");
        assert!(fault("jobs:\n  a:\n    steps: [\n").starts_with("line "));
    }

    #[test]
    fn rejects_what_it_cannot_run() {
        let bad = [
            "retries: 11",
            "cpu: -1",
            "cpu: .nan",
            "cpu: lots",
            "shards: many",
            "shards: 1.5",
            "shell: fish",
            "shell: cmd\n    image: alpine",
            "cache: ../x",
            "memory: 1t",
            "memory: 99999999999999999999g",
            "image: 3",
            "timeout-secs: 0",
            "colour: red",
        ];

        for line in bad {
            assert!(stages(&job(&format!("    {line}\n"))).is_err(), "{line}");
        }

        for text in
            ["", "jobs:", "jobs: {}", "jobs: [a]", "jobs:\n  a b:\n    steps: [{run: ls}]\n", "jobs:\n  a:\n    steps: [ls]\n"]
        {
            assert!(stages(text).is_err(), "{text}");
        }
    }

    #[test]
    fn rejects_cycles() {
        let step = "steps: [{run: ls}]";

        assert!(
            fault(&format!("jobs:\n  a: {{needs: b, {step}}}\n  b: {{needs: [a], {step}}}\n  c: {{{step}}}\n")).contains("cycle")
        );
        assert_eq!(read(&format!("jobs:\n  a: {{needs: [b, b], {step}}}\n  b: {{{step}}}\n")).len(), 2);
    }
}
