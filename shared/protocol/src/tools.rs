use serde::{Deserialize, Serialize};

/// A tool an agent looks for on its machine, and the packages that install it.
pub struct Entry {
    pub name: &'static str,
    pub winget: Option<Winget>,
    pub apt: Option<&'static str>,
}

#[derive(Clone, Copy)]
pub struct Winget {
    pub id: &'static str,
    /// Installs for one user, so it needs no administrator.
    pub per_user: bool,
    /// Whether the package declares a scope that winget can be asked for.
    pub scoped: bool,
}

const fn machine(id: &'static str) -> Option<Winget> {
    Some(Winget {
        id,
        per_user: false,
        scoped: false,
    })
}

const fn user(id: &'static str) -> Option<Winget> {
    Some(Winget {
        id,
        per_user: true,
        scoped: true,
    })
}

const fn unscoped(id: &'static str) -> Option<Winget> {
    Some(Winget {
        id,
        per_user: true,
        scoped: false,
    })
}

const fn entry(name: &'static str, winget: Option<Winget>, apt: Option<&'static str>) -> Entry {
    Entry { name, winget, apt }
}

pub const CATALOG: &[Entry] = &[
    entry("cargo", unscoped("Rustlang.Rustup"), Some("cargo")),
    entry("cmake", machine("Kitware.CMake"), Some("cmake")),
    entry("dotnet", machine("Microsoft.DotNet.SDK.8"), Some("dotnet-sdk-8.0")),
    entry("gcc", None, Some("gcc")),
    entry("git", machine("Git.Git"), Some("git")),
    entry("go", machine("GoLang.Go"), Some("golang-go")),
    entry("java", machine("EclipseAdoptium.Temurin.21.JDK"), Some("default-jdk")),
    entry("make", None, Some("make")),
    entry("maven", None, Some("maven")),
    entry("node", machine("OpenJS.NodeJS.LTS"), Some("nodejs")),
    entry("php", machine("PHP.PHP.8.3"), Some("php-cli")),
    entry("python", user("Python.Python.3.12"), Some("python3")),
    entry("ruby", machine("RubyInstallerTeam.Ruby.3.3"), Some("ruby")),
];

pub fn entry_of(name: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|entry| entry.name == name)
}

/// Whether a machine of this system can install the tool.
pub fn installable(os: &str, name: &str) -> bool {
    entry_of(name).is_some_and(|entry| match os {
        "windows" => entry.winget.is_some(),
        "linux" => entry.apt.is_some(),
        _ => false,
    })
}

/// Why a task cannot require these tools.
pub fn unknown(requires: &[String]) -> Option<String> {
    let name = requires.iter().find(|name| entry_of(name).is_none())?;
    let known: Vec<&str> = CATALOG.iter().map(|entry| entry.name).collect();

    Some(format!("unknown tool {name:?}: a task can require {}", known.join(", ")))
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub version: String,
}

/// What the owner of the cluster asks a node to install.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewInstall {
    pub tool: String,
}

/// An installation the server hands to the agent of a node.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct InstallOrder {
    pub id: String,
    pub tool: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstallState {
    #[default]
    Pending,
    Running,
    Succeeded,
    Failed,
}

/// What the agent says about an installation while it runs and when it ends.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct InstallReport {
    pub id: String,
    pub state: InstallState,
    /// The end of the output of the package manager.
    pub log: String,
}

/// An installation asked of a node, and who asked for it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Install {
    pub id: String,
    pub tool: String,
    pub requested_by: String,
    pub requested_ms: u64,
    pub state: InstallState,
    #[serde(default)]
    pub log: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_ms: Option<u64>,
}

impl Install {
    pub fn finished(&self) -> bool {
        matches!(self.state, InstallState::Succeeded | InstallState::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_catalog_is_required_and_installed() {
        assert_eq!(unknown(&["go".into(), "git".into()]), None);
        assert!(unknown(&["rm -rf /".into()]).unwrap().starts_with("unknown tool"));
        assert!(installable("linux", "gcc"));
        assert!(!installable("windows", "gcc"));
        assert!(!installable("macos", "git"));
        assert!(!installable("linux", "curl"));
    }
}
