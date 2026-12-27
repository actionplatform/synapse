use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::install::Step;

/// The official build of a tool that installs into a folder of the user, so it needs no administrator.
pub(crate) struct Portable {
    pub(crate) name: &'static str,
    url: &'static str,
    sha256: &'static str,
    /// The folder the archive holds everything in, or nothing.
    top: &'static str,
    /// Where the program is, inside the folder of the tool.
    bin: &'static str,
    /// The download is an installer, not a zip.
    setup: bool,
    flag: &'static str,
}

pub(crate) const PORTABLE: &[Portable] = &[
    Portable {
        name: "cmake",
        url: "https://github.com/Kitware/CMake/releases/download/v4.5.2/cmake-4.5.2-windows-x86_64.zip",
        sha256: "146cb18047db605762c0ac1297fc52236d6d03ac0b866a40bbd680534d96d01d",
        top: "cmake-4.5.2-windows-x86_64",
        bin: "bin",
        setup: false,
        flag: "--version",
    },
    Portable {
        name: "dotnet",
        url: "https://builds.dotnet.microsoft.com/dotnet/Sdk/8.0.428/dotnet-sdk-8.0.428-win-x64.zip",
        sha256: "3528049a139fa0e336e340c82c1266532f497a4ba439747eca647078691c49c5",
        top: "",
        bin: "",
        setup: false,
        flag: "--version",
    },
    Portable {
        name: "git",
        url: "https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/MinGit-2.56.1.2-64-bit.zip",
        sha256: "e9a9cad9be796c049d2bf709aadb728d85615011675b8e0c67548bda66f30d28",
        top: "",
        bin: "cmd",
        setup: false,
        flag: "--version",
    },
    Portable {
        name: "go",
        url: "https://go.dev/dl/go1.27.5.windows-amd64.zip",
        sha256: "d32fac0b088b92c35df5c230fd5e8a71f3b68c5196c5c53dd349cbcb989e1847",
        top: "go",
        bin: "bin",
        setup: false,
        flag: "version",
    },
    Portable {
        name: "java",
        url: "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.13.1%2B2/OpenJDK21U-jdk_x64_windows_hotspot_21.0.13.1_2.zip",
        sha256: "bbebea1469996b276683c9299c227b294f85c847039c82633218186a4ad4fbf2",
        top: "jdk-21.0.13.1+2",
        bin: "bin",
        setup: false,
        flag: "-version",
    },
    Portable {
        name: "node",
        url: "https://nodejs.org/dist/v26.15.1/node-v26.15.1-win-x64.zip",
        sha256: "d2547f11d5f9b9d227c73ae32ce7c47ea9acfdf1fe77421268909c5e0c37de1e",
        top: "node-v26.15.1-win-x64",
        bin: "",
        setup: false,
        flag: "--version",
    },
    Portable {
        name: "php",
        url: "https://windows.php.net/downloads/releases/archives/php-8.3.38-nts-Win32-vs16-x64.zip",
        sha256: "609140c75d5a7af995ab350be3f5a0013940b9c36bfb5d7396ce11c94a50ca03",
        top: "",
        bin: "",
        setup: false,
        flag: "--version",
    },
    Portable {
        name: "ruby",
        url: "https://github.com/oneclick/rubyinstaller2/releases/download/RubyInstaller-3.3.14-1/rubyinstaller-3.3.14-1-x64.exe",
        sha256: "7554720ebd44b8454fb48881253f2909271d267d2f290cff4789e5aa65b83133",
        top: "",
        bin: "bin",
        setup: true,
        flag: "--version",
    },
];

pub(crate) fn of(name: &str) -> Option<&'static Portable> {
    PORTABLE.iter().find(|portable| portable.name == name)
}

/// The folder of the user that holds the tools the agent installed.
pub(crate) fn root() -> Option<PathBuf> {
    let data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join("AppData").join("Local")));

    data.map(|data| data.join("Synapse").join("tools"))
}

fn folder(root: &Path, portable: &Portable) -> PathBuf {
    let folder = root.join(portable.name);

    if portable.bin.is_empty() {
        folder
    } else {
        folder.join(portable.bin)
    }
}

/// The folders to add to the path for the tools installed below `root`.
#[cfg(any(windows, test))]
pub(crate) fn dirs(root: &Path) -> Vec<PathBuf> {
    PORTABLE
        .iter()
        .map(|portable| (folder(root, portable), format!("{}.exe", portable.name)))
        .filter(|(dir, program)| dir.join(program).is_file())
        .map(|(dir, _)| dir)
        .collect()
}

/// A program of Windows by its full path, because the path of the machine may offer another one with its name.
fn system(program: &str) -> OsString {
    match std::env::var_os("SystemRoot") {
        Some(windows) => Path::new(&windows).join("System32").join(program).into_os_string(),
        None => program.into(),
    }
}

/// Downloads, checks and unpacks a tool below `root`, and then asks it for its version.
pub(crate) fn steps(portable: &Portable, root: &Path) -> Vec<Step> {
    let text = |path: &Path| path.display().to_string();
    let program = |name: &str| system(name).to_string_lossy().into_owned();
    let target = root.join(portable.name);
    let staging = root.join(format!("{}.new", portable.name));
    let download = staging.join(if portable.setup { "setup.exe" } else { "archive.zip" });

    let mut steps = vec![
        Step::Empty(staging.clone()),
        Step::Run(vec![
            program("curl.exe"),
            "--fail".into(),
            "--silent".into(),
            "--show-error".into(),
            "--location".into(),
            "--retry".into(),
            "3".into(),
            "--output".into(),
            text(&download),
            portable.url.into(),
        ]),
        Step::Verify(download.clone(), portable.sha256),
    ];

    if portable.setup {
        steps.push(Step::Run(vec![
            text(&download),
            "/verysilent".into(),
            "/currentuser".into(),
            "/suppressmsgboxes".into(),
            "/norestart".into(),
            "/tasks=".into(),
            format!("/dir={}", text(&target)),
        ]));
    } else {
        let unpacked = staging.join("unpacked");

        steps.push(Step::Empty(unpacked.clone()));
        steps.push(Step::Run(vec![program("tar.exe"), "-xf".into(), text(&download), "-C".into(), text(&unpacked)]));
        steps.push(Step::Replace(unpacked.join(portable.top), target));
    }

    let installed = folder(root, portable).join(format!("{}.exe", portable.name));

    steps.push(Step::Delete(staging));
    steps.push(Step::Run(vec![text(&installed), portable.flag.into()]));

    steps
}

#[cfg(test)]
mod tests {
    use synapse_protocol::tools::{entry_of, CATALOG};

    use super::*;

    #[test]
    fn every_tool_that_needs_an_administrator_has_a_build_for_the_user() {
        let needs = CATALOG.iter().filter(|entry| entry.winget.is_some_and(|package| !package.per_user));

        assert_eq!(needs.map(|entry| entry.name).collect::<Vec<_>>(), PORTABLE.iter().map(|p| p.name).collect::<Vec<_>>());

        for portable in PORTABLE {
            assert!(entry_of(portable.name).is_some());
            assert!(portable.url.starts_with("https://"));
            assert_eq!(portable.sha256.len(), 64);
        }
    }

    #[test]
    fn a_folder_joins_the_path_once_its_program_is_there() {
        let root = crate::files::private_dir(&std::env::temp_dir()).unwrap();

        assert!(dirs(&root).is_empty());

        std::fs::create_dir_all(root.join("go").join("bin")).unwrap();
        std::fs::write(root.join("go").join("bin").join("go.exe"), "").unwrap();

        assert_eq!(dirs(&root), [root.join("go").join("bin")]);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "downloads every tool from the internet"]
    fn every_build_installs_for_the_user_and_is_detected() {
        let root = crate::files::private_dir(&std::env::temp_dir()).unwrap();
        let log = root.join("install.log");

        for portable in PORTABLE {
            let done = crate::install::run(&steps(portable, &root), &log, crate::install::LIMIT, || false, || {});

            assert_eq!(done, Ok(()), "{}: {}", portable.name, std::fs::read_to_string(&log).unwrap_or_default());
        }

        let path = std::env::join_paths(dirs(&root)).unwrap();
        let found = crate::tools::Scanner::default().scan_in(&path);
        let names: Vec<&str> = found.iter().map(|tool| tool.name.as_str()).collect();

        assert_eq!(names, PORTABLE.iter().map(|portable| portable.name).collect::<Vec<_>>());
        assert!(found.iter().all(|tool| !tool.version.is_empty()), "{found:?}");
    }
}
