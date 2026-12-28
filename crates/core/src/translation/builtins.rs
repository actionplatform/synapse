use crate::translation::json::Json;
use crate::translation::plan::Notes;
use crate::translation::shell::{quote, Value, Values};
use crate::translation::text::trim;
use crate::translation::unsupported::{refuse, Result};

pattern!(REPOSITORY, r"^[0-9A-Za-z_.-]+/[0-9A-Za-z_.-]+$");
pattern!(PYTHON_FILE, r"(?:^|/)(?:\.python-version|pyproject\.toml)$");
pattern!(NODE_FILE, r"(?:^|/)(?:\.nvmrc|\.node-version)$");

const CHECKOUT_INPUTS: [&str; 13] = [
    "repository",
    "ref",
    "submodules",
    "fetch-depth",
    "path",
    "token",
    "persist-credentials",
    "clean",
    "set-safe-directory",
    "fetch-tags",
    "show-progress",
    "github-server-url",
    "allow-unsafe-pr-checkout",
];

const PYPROJECT: &str =
    r#"case FILE in *.toml) sed -n 's/^ *requires-python *= *["'"'"']\([^"'"'"']*\).*/\1/p' FILE ;; *) cat FILE ;; esac"#;
const NODE_VERSION: &str = r"tr -d '\r\n' < FILE";

pub struct Job<'a> {
    pub repository: &'a str,
    pub reference: &'a str,
    pub notes: &'a Notes,
}

pub type Builtin = fn(&Values, &Job) -> Result<String>;

pub fn builtin(name: &str) -> Option<Builtin> {
    match name {
        "actions/checkout" => Some(checkout),
        "actions/setup-python" => Some(python),
        "actions/setup-node" => Some(node),
        "actions/cache" | "actions/cache/restore" | "actions/cache/save" => Some(cache),
        "actions/upload-artifact"
        | "actions/upload-artifact/merge"
        | "actions/download-artifact"
        | "actions/upload-pages-artifact" => Some(artifact),
        "actions/configure-pages"
        | "actions/deploy-pages"
        | "actions/dependency-review-action"
        | "actions/attest"
        | "actions/attest-build-provenance"
        | "actions/attest-sbom"
        | "github/codeql-action/init"
        | "github/codeql-action/autobuild"
        | "github/codeql-action/analyze"
        | "github/codeql-action/upload-sarif" => Some(service),
        _ => None,
    }
}

pub fn git_url(repository: &str) -> String {
    let name = trim(repository).trim_end_matches('/');

    if REPOSITORY.is_match(name) {
        format!("https://github.com/{}.git", name.strip_suffix(".git").unwrap_or(name))
    } else {
        name.to_string()
    }
}

fn text(inputs: &Values, name: &str) -> Result<String> {
    match inputs.get(name) {
        None => Ok(String::new()),
        Some(Value::Json(value)) => Ok(value.string()),
        Some(Value::Dynamic(_)) => refuse(format!("\"{name}\" is known only while the job runs")),
    }
}

fn given<'a>(inputs: &'a Values, name: &str) -> Option<&'a Value> {
    inputs.get(name).filter(|value| value.truthy())
}

fn or(text: String, fallback: &str) -> String {
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

fn checkout(inputs: &Values, job: &Job) -> Result<String> {
    let chosen = given(inputs, "repository");

    let own = match chosen {
        None => true,
        Some(Value::Json(Json::String(name))) => name == job.repository,
        Some(_) => false,
    };

    if chosen.is_none() && job.repository.is_empty() {
        return refuse("fill in the repository to check out the code");
    }

    for name in inputs.keys().filter(|name| !CHECKOUT_INPUTS.contains(&name.as_str())) {
        job.notes.change(format!("checkout: the input \"{name}\" has no effect"));
    }

    let url = match chosen {
        None => quote(&git_url(job.repository)),
        Some(Value::Json(name)) => quote(&git_url(&name.string())),
        Some(Value::Dynamic(name)) => format!("https://github.com/{}.git", name.word),
    };

    let reference = match given(inputs, "ref") {
        Some(reference) => reference.word(),
        None => quote(if own { job.reference } else { "" }),
    };

    let path = text(inputs, "path")?;
    let submodules = or(text(inputs, "submodules")?.to_lowercase(), "false");
    let depth = or(text(inputs, "fetch-depth")?, "1");
    let path = if path.is_empty() { path } else { format!("/{}", quote(&path)) };

    Ok(format!(
        "sy_checkout {url} {reference} \"$GITHUB_WORKSPACE\"{path} {} {} {}",
        quote(&depth),
        quote(&submodules),
        u8::from(own)
    ))
}

fn versioned(command: &str, inputs: &Values, name: &str, supported: fn(&str) -> bool, read: &str) -> Result<String> {
    if let Some(version) = given(inputs, name) {
        return Ok(format!("{command} {}", version.word()));
    }

    let file = format!("{name}-file");
    let source = text(inputs, &file)?;

    if source.is_empty() {
        return Ok(format!("{command} ''"));
    }

    if !supported(&source) {
        return refuse(format!("\"{file}: {source}\" is not supported, give the version"));
    }

    Ok(format!("{command} \"$(cd \"$GITHUB_WORKSPACE\" && {})\"", read.replace("FILE", &quote(&source))))
}

fn python(inputs: &Values, _: &Job) -> Result<String> {
    text(inputs, "python-version-file")?;

    versioned("sy_setup_python", inputs, "python-version", |file| PYTHON_FILE.is_match(file), PYPROJECT)
}

fn node(inputs: &Values, job: &Job) -> Result<String> {
    if given(inputs, "registry-url").is_some() {
        job.notes.change("setup-node: the registry and its token are not set up, so publishing a package fails");
    }

    versioned("sy_setup_node", inputs, "node-version", |file| NODE_FILE.is_match(file), NODE_VERSION)
}

fn cache(_: &Values, job: &Job) -> Result<String> {
    job.notes.change("Caches are not kept between runs: cache steps do nothing");

    Ok("echo 'Synapse keeps no cache'".to_string())
}

fn artifact(_: &Values, _: &Job) -> Result<String> {
    refuse("files do not pass between jobs, so artifacts are not stored")
}

fn service(_: &Values, _: &Job) -> Result<String> {
    refuse("it needs a service that exists only on GitHub")
}
