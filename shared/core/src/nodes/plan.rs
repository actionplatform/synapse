use std::path::PathBuf;

use synapse_protocol::tools::{entry_of, CATALOG};

use super::portable;

/// What the agent may do on this machine to install.
#[derive(Clone, Copy, Debug, Default)]
pub struct Rights {
    /// Runs as root, or as an elevated administrator.
    pub admin: bool,
    /// May become root without a password.
    pub sudo: bool,
}

#[derive(Debug)]
pub enum Step {
    Run(Vec<String>),
    /// The download has to have this SHA-256.
    Verify(PathBuf, &'static str),
    /// Leaves an empty folder.
    Empty(PathBuf),
    /// Moves the first folder to the place of the second.
    Replace(PathBuf, PathBuf),
    Delete(PathBuf),
}

/// The steps that install a tool of the catalog, or why this machine cannot.
pub fn plan(os: &str, tool: &str, rights: Rights) -> Result<Vec<Step>, String> {
    let entry = entry_of(tool).ok_or_else(|| format!("{tool:?} is not in the catalog of tools"))?;
    let command = |parts: &[&str]| parts.iter().map(|part| part.to_string()).collect::<Vec<_>>();
    let none = || format!("Synapse cannot install {tool} on {os}");

    match os {
        "windows" => {
            let package = entry.winget.ok_or_else(none)?;

            if !package.per_user && !rights.admin {
                let build = portable::of(tool).filter(|_| cfg!(not(target_arch = "x86")));
                let root = portable::root();

                return match (build, root) {
                    (Some(build), Some(root)) => Ok(portable::steps(build, &root)),
                    _ => Err(format!("installing {tool} needs an agent that runs as administrator")),
                };
            }

            let mut install = command(&[
                "winget",
                "install",
                "--exact",
                "--id",
                package.id,
                "--source",
                "winget",
                "--silent",
                "--disable-interactivity",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ]);

            if package.scoped {
                install.extend(command(&["--scope", "user"]));
            }

            Ok(vec![Step::Run(install)])
        }
        "linux" => {
            let package = entry.apt.ok_or_else(none)?;
            let root: &[&str] = match (rights.admin, rights.sudo) {
                (true, _) => &[],
                (false, true) => &["sudo", "-n"],
                _ => {
                    return Err(format!("installing {tool} needs root: run the agent as root, or allow sudo without a password"))
                }
            };
            let apt = |parts: &[&str]| {
                let mut all = command(root);
                all.extend(command(&["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "-o", "DPkg::Lock::Timeout=60", "-y"]));
                all.extend(command(parts));

                all
            };

            Ok(vec![Step::Run(apt(&["update"])), Step::Run(apt(&["install", package]))])
        }
        _ => Err(none()),
    }
}

/// Whether an agent with these rights can install at least one tool of the catalog.
pub fn installs_any(os: &str, rights: Rights) -> bool {
    CATALOG.iter().any(|entry| plan(os, entry.name, rights).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOBODY: Rights = Rights {
        admin: false,
        sudo: false,
    };
    const ADMIN: Rights = Rights {
        admin: true,
        sudo: false,
    };

    fn command(step: &Step) -> &[String] {
        match step {
            Step::Run(parts) => parts,
            other => panic!("{other:?} runs nothing"),
        }
    }

    #[test]
    fn only_a_tool_of_the_catalog_is_installed() {
        assert!(plan("linux", "go; rm -rf /", ADMIN).unwrap_err().contains("catalog"));
        assert!(plan("macos", "go", ADMIN).unwrap_err().contains("cannot install"));
    }

    #[test]
    fn missing_rights_fail_before_anything_runs() {
        assert!(plan("linux", "go", NOBODY).unwrap_err().contains("needs root"));
        assert!(command(&plan("windows", "python", NOBODY).unwrap()[0]).ends_with(&["--scope".to_string(), "user".to_string()]));
    }

    #[test]
    fn linux_without_rights_offers_no_installation() {
        assert!(!installs_any("linux", NOBODY));
        assert!(installs_any("linux", ADMIN));
        assert!(installs_any("windows", NOBODY));
        assert!(!installs_any("macos", ADMIN));
    }

    #[test]
    fn rustup_is_installed_for_the_user_without_naming_a_scope() {
        let steps = plan("windows", "cargo", NOBODY).unwrap();

        assert!(!command(&steps[0]).contains(&"--scope".to_string()));
    }

    #[cfg(not(target_arch = "x86"))]
    #[test]
    fn windows_without_administrator_installs_a_checked_build_for_the_user() {
        let user = plan("windows", "go", NOBODY).unwrap();
        let admin = plan("windows", "go", ADMIN).unwrap();

        assert!(user.iter().any(|step| matches!(step, Step::Verify(..))));
        assert!(!user.iter().any(|step| matches!(step, Step::Run(parts) if parts[0] == "winget")));
        assert_eq!(command(&admin[0])[0], "winget");
    }

    #[test]
    fn linux_uses_apt_as_root_or_through_sudo() {
        let root = plan("linux", "go", ADMIN).unwrap();
        let sudo = plan(
            "linux",
            "go",
            Rights {
                admin: false,
                sudo: true,
            },
        )
        .unwrap();

        assert_eq!(command(&root[1]).first().unwrap(), "env");
        assert_eq!(command(&root[1]).last().unwrap(), "golang-go");
        assert_eq!(command(&sudo[0])[..2], ["sudo", "-n"]);
    }
}
