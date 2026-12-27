use super::translator::Translator;
use super::types::{Doc, Source};
use super::values::record;
use crate::translation::builtins::git_url;
use crate::translation::unsupported::{refuse, Failure, Result};
use crate::translation::yaml;

pattern!(HOSTED, r"^https://github\.com/([0-9A-Za-z_.-]+/[0-9A-Za-z_.-]+?)\.git$");

const READ_WORK: usize = 1 << 18;

pub fn read_file(translator: &mut Translator, source: &Source, path: &str) -> Result<Option<String>> {
    let url = git_url(&source.repository);

    let Some(repository) = HOSTED.captures(&url).map(|found| found[1].to_string()) else {
        return refuse(if source.repository.is_empty() {
            format!("fill in the repository to read \"{path}\"")
        } else {
            format!("\"{path}\" can be read only from a repository on GitHub")
        });
    };

    let reference = if source.reference.is_empty() { "HEAD" } else { &source.reference };
    let place = [repository, reference.to_string(), path.to_string()];

    if let Some(text) = translator.files.get(&place) {
        translator.budget.spend(text.as_ref().map_or(0, String::len))?;

        return Ok(text.clone());
    }

    translator.budget.spend(READ_WORK)?;

    let [repository, reference, path] = &place;
    let text = (translator.options.read)(repository, reference, path).map_err(Failure::broken)?;
    let text = text.map(|text| text.replace("\r\n", "\n"));

    translator.budget.spend(text.as_ref().map_or(0, String::len))?;
    translator.files.insert(place, text.clone());

    Ok(text)
}

pub fn read_action(translator: &mut Translator, source: &Source, path: &str) -> Result<Doc> {
    let folder = if path.is_empty() { String::new() } else { format!("{path}/") };

    for name in ["action.yml", "action.yaml"] {
        if let Some(text) = read_file(translator, source, &format!("{folder}{name}"))? {
            return Ok(record(Some(&yaml::parse(&text)?)));
        }
    }

    let path = if path.is_empty() { String::new() } else { format!("/{path}") };
    let reference = if source.reference.is_empty() { String::new() } else { format!("@{}", source.reference) };

    refuse(format!("no action.yml in {}{path}{reference}, or the repository is private", source.repository))
}
