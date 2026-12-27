use std::collections::BTreeMap;

use synapse_protocol::translation::TranslationInfo;
use synapse_protocol::workflow::NewStage;

use crate::translation::plan::{Entry, Options, Translation};
use crate::translation::{detect, synapse, translate_github, translate_jenkins, Format};

const CHUNK: usize = 16_000;
pub(crate) const DEFAULT_TIMEOUT: u64 = 3600;

/// Reads a pipeline of any known format and gives the stages to send to a server.
pub fn translate(text: &str, options: &Options) -> TranslationInfo {
    let format = detect(text);

    let Translation { plan, problem } = match format {
        Format::Synapse => return native(text),
        Format::Github => translate_github(text, options),
        Format::Jenkins => translate_jenkins(text, options),
    };

    TranslationInfo {
        format,
        stages: plan.stages.into_iter().map(stage).collect(),
        notes: plan.notes,
        parameters: plan.parameters,
        sources: plan.sources,
        checkout: plan.checkout,
        problem,
    }
}

fn native(text: &str) -> TranslationInfo {
    let (stages, problem) = match synapse::stages(text) {
        Ok(stages) => (stages, None),
        Err(problem) => (Vec::new(), Some(problem)),
    };

    TranslationInfo {
        format: Format::Synapse,
        stages,
        notes: Vec::new(),
        parameters: Vec::new(),
        sources: Vec::new(),
        checkout: false,
        problem,
    }
}

fn stage((name, stage): Entry) -> NewStage {
    let (command, env) = split(stage.command);
    let given = |text: String| Some(text).filter(|text| !text.is_empty());
    let image = given(stage.image);

    NewStage {
        name,
        label: given(stage.label),
        summary: given(stage.summary),
        needs: stage.needs,
        when: stage.when,
        optional: stage.optional.unwrap_or_default(),
        groups: stage.groups,
        reports: stage.reports.unwrap_or_default(),
        shards: stage.shards.max(1),
        command,
        runs_on: labels(stage.runs_on, image.is_some(), None),
        image,
        env,
        memory_mb: stage.memory_mb,
        timeout_secs: stage.timeout_secs.unwrap_or(DEFAULT_TIMEOUT),
        ..NewStage::default()
    }
}

/// The labels a node must have, with the ones that the image and the shell need.
pub(crate) fn labels(given: Vec<String>, image: bool, shell: Option<&str>) -> Vec<String> {
    let needed = [(image, "docker"), (shell == Some("cmd"), "windows")];
    let needed = needed.into_iter().filter(|(needed, _)| *needed).map(|(_, label)| label.to_string());
    let mut labels: Vec<String> = Vec::new();

    for label in given.into_iter().chain(needed) {
        if !labels.contains(&label) {
            labels.push(label);
        }
    }

    labels
}

/// Moves a long script to variables, because a command line has a limit on some systems. Backslashes travel as the
/// character 1, which Windows does not change in variables.
fn split(script: String) -> (String, BTreeMap<String, String>) {
    if script.encode_utf16().count() <= CHUNK {
        return (script, BTreeMap::new());
    }

    let mut parts = vec![String::new()];
    let mut size = 0;

    for letter in script.chars() {
        if size + letter.len_utf16() > CHUNK {
            parts.push(String::new());
            size = 0;
        }

        size += letter.len_utf16();
        parts.last_mut().expect("a part").push(if letter == '\\' { '\u{1}' } else { letter });
    }

    let names: Vec<String> = (1..=parts.len()).map(|number| format!("SYNAPSE_SCRIPT_{number}")).collect();
    let values: String = names.iter().map(|name| format!("${name}")).collect();

    let command =
        format!("sy_script=$(printf %s \"{values}\" | tr '\\001' '\\\\'); unset {}; eval \"$sy_script\"", names.join(" "));

    (command, names.into_iter().zip(parts).collect())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn read(text: &str) -> TranslationInfo {
        let options = Options {
            repository: String::new(),
            reference: String::new(),
            inputs: HashMap::new(),
            read: &|_, _, _| Ok(None),
        };

        translate(text, &options)
    }

    #[test]
    fn gives_the_stages_of_each_format() {
        let native = read("jobs:\n  a:\n    steps:\n      - run: ls\n");
        let github = read("on: push\njobs:\n  a:\n    runs-on: x\n    container: node:22\n    steps:\n      - run: ls\n");
        let jenkins = read("pipeline { agent any\n stages { stage('a') { steps { sh 'ls' } } } }");

        assert_eq!((native.format, github.format, jenkins.format), (Format::Synapse, Format::Github, Format::Jenkins));
        assert_eq!((native.stages.len(), github.stages.len(), jenkins.stages.len()), (1, 1, 1));
        assert_eq!(github.stages[0].runs_on.iter().filter(|label| *label == "docker").count(), 1);
        assert!(github.problem.is_none() && github.stages[0].label.is_some());
    }

    #[test]
    fn a_long_script_travels_in_variables() {
        let script = format!("{}\u{1f600}\\n{}", "a".repeat(CHUNK - 1), "b".repeat(CHUNK));
        let (command, parts) = split(script.clone());
        let joined: String = parts.values().map(String::as_str).collect();

        assert_eq!(parts.len(), 3);
        assert_eq!(joined.replace('\u{1}', "\\"), script);
        assert!(command
            .starts_with("sy_script=$(printf %s \"$SYNAPSE_SCRIPT_1$SYNAPSE_SCRIPT_2$SYNAPSE_SCRIPT_3\" | tr '\\001' '\\\\');"));
        assert_eq!(split("ls".into()), ("ls".to_string(), BTreeMap::new()));
    }
}
