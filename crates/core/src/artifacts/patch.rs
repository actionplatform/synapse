use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, ensure, Result};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
use similar::TextDiff;
use synapse_protocol::project::{Project, ProjectFile};
use walkdir::WalkDir;

const MAX_FILES: usize = 1000;
const MAX_TEXT: u64 = 4 << 20;
const MAX_ARTIFACT: u64 = 1 << 30;
const DIFF_TIME: Duration = Duration::from_secs(10);

pub fn patterns(texts: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();

    for text in texts {
        set.add(GlobBuilder::new(text).literal_separator(true).build()?);
    }

    Ok(set.build()?)
}

/// The regular files below `dir` with their names inside it. Links are neither followed nor listed.
fn walk(dir: &Path, ignored: bool) -> Result<Vec<(String, PathBuf)>> {
    let mut walker = WalkBuilder::new(dir);

    walker.standard_filters(false).git_ignore(!ignored).require_git(false).filter_entry(|entry| entry.file_name() != ".git");

    let mut files = Vec::new();

    for entry in walker.build() {
        let entry = entry?;

        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }

        let parts: Option<Vec<&str>> = entry.path().strip_prefix(dir)?.iter().map(|part| part.to_str()).collect();
        let name = parts.ok_or_else(|| anyhow!("the name of {} is not UTF-8", entry.path().display()))?.join("/");

        files.push((name, entry.into_path()));
    }

    files.sort();

    Ok(files)
}

/// Refuses an ignore file that the walk would wait for or hold whole in memory, such as a pipe or a link to a device.
fn check_ignore_files(dir: &Path) -> Result<()> {
    for entry in WalkDir::new(dir).into_iter().filter_entry(|entry| entry.file_name() != ".git") {
        let entry = entry?;

        if entry.file_name() != ".gitignore" || entry.file_type().is_dir() {
            continue;
        }

        let readable = entry.file_type().is_file() && entry.metadata()?.len() <= MAX_TEXT;

        ensure!(readable, "{} is not a file that Git can read", entry.path().strip_prefix(dir)?.display());
    }

    Ok(())
}

/// The files that match a pattern, also those that Git ignores.
pub fn matching(dir: &Path, patterns: &GlobSet) -> Result<Vec<(String, PathBuf)>> {
    if patterns.is_empty() {
        return Ok(Vec::new());
    }

    let files: Vec<_> = walk(dir, true)?.into_iter().filter(|(name, _)| patterns.is_match(name)).collect();

    ensure!(files.len() <= MAX_FILES, "{} files match the artifacts, and a task returns at most {MAX_FILES}", files.len());

    Ok(files)
}

/// Reads a file to return, unless it is too large to hold in memory.
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let size = fs::symlink_metadata(path)?.len();

    ensure!(size <= MAX_ARTIFACT, "{size} bytes are too many to return");

    Ok(fs::read(path)?)
}

/// Whether a folder on the way to a file of the project became a link, which could lead out of the project.
fn behind_link(dir: &Path, name: &str) -> bool {
    let folders = Path::new(name).ancestors().skip(1);

    folders.filter_map(|folder| fs::symlink_metadata(dir.join(folder)).ok()).any(|metadata| metadata.is_symlink())
}

#[cfg(unix)]
fn mode(path: &Path) -> &'static str {
    use std::os::unix::fs::PermissionsExt;

    match fs::metadata(path) {
        Ok(metadata) if metadata.permissions().mode() & 0o100 != 0 => "100755",
        _ => "100644",
    }
}

#[cfg(not(unix))]
fn mode(_path: &Path) -> &'static str {
    "100644"
}

/// Git ends a name that has a space with a tab.
fn named(side: &str, name: &str) -> String {
    let end = if name.contains(' ') { "\t" } else { "" };

    format!("{side}/{name}{end}")
}

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok().filter(|text| !text.contains('\0'))
}

enum Change<'a> {
    New(&'a Path),
    Gone { executable: bool },
    Edited,
}

fn diff(name: &str, change: &Change, old: &str, new: &str) -> String {
    let (header, before, after) = match change {
        Change::New(path) => (format!("new file mode {}\n", mode(path)), "/dev/null".into(), named("b", name)),
        Change::Gone { executable } => {
            let mode = if *executable { "100755" } else { "100644" };

            (format!("deleted file mode {mode}\n"), named("a", name), "/dev/null".into())
        }
        Change::Edited => (String::new(), named("a", name), named("b", name)),
    };

    let lines = TextDiff::configure().timeout(DIFF_TIME).diff_lines(old, new);

    format!("diff --git a/{name} b/{name}\n{header}{}", lines.unified_diff().context_radius(3).header(&before, &after))
}

/// What a command changed in its project, in the format of `git apply`. New files that match `returned`, or that the
/// project ignores, are left out. The first lines name the changes that a text cannot show.
pub fn patch(
    dir: &Path,
    project: &Project,
    returned: &GlobSet,
    original: impl Fn(&ProjectFile) -> Result<Vec<u8>>,
) -> Result<Option<String>> {
    let known: HashMap<&str, &ProjectFile> = project.files.iter().map(|file| (file.path.as_str(), file)).collect();
    let mut left_out = Vec::new();
    let mut body = String::new();

    for file in &project.files {
        if behind_link(dir, &file.path) {
            left_out.push(file.path.as_str());
            continue;
        }

        let path = dir.join(&file.path);
        let metadata = fs::symlink_metadata(&path).ok();

        if metadata.as_ref().is_some_and(|metadata| !metadata.is_file() || metadata.len() > MAX_TEXT) || file.size > MAX_TEXT {
            let same = metadata.is_some_and(|metadata| metadata.is_file() && metadata.len() == file.size);

            if !same || fs::read(&path)? != original(file)? {
                left_out.push(file.path.as_str());
            }

            continue;
        }

        let new = metadata.map(|_| fs::read(&path)).transpose()?;
        let old = original(file)?;

        if new.as_ref() == Some(&old) {
            continue;
        }

        let change = match new {
            Some(_) => Change::Edited,
            None => Change::Gone {
                executable: file.executable,
            },
        };

        match (text(&old), text(new.as_deref().unwrap_or_default())) {
            (Some(old), Some(new)) => body.push_str(&diff(&file.path, &change, old, new)),
            _ => left_out.push(&file.path),
        }
    }

    check_ignore_files(dir)?;

    let added: Vec<_> = walk(dir, false)?
        .into_iter()
        .filter(|(name, _)| !known.contains_key(name.as_str()) && !returned.is_match(name))
        .collect();

    ensure!(added.len() <= MAX_FILES, "the command created {} files that the project does not ignore", added.len());

    for (name, path) in &added {
        if fs::symlink_metadata(path)?.len() > MAX_TEXT {
            left_out.push(name);
            continue;
        }

        match text(&fs::read(path)?) {
            Some(new) => body.push_str(&diff(name, &Change::New(path), "", new)),
            None => left_out.push(name),
        }
    }

    if body.is_empty() && left_out.is_empty() {
        return Ok(None);
    }

    let notes: String = left_out.iter().map(|name| format!("# changed, not in this patch: {name}\n")).collect();

    Ok(Some(notes + &body))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::folder::private_dir;

    fn write(dir: &Path, name: &str, content: impl AsRef<[u8]>) {
        let path = dir.join(name);

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn names(dir: &Path, texts: &[&str]) -> Vec<String> {
        let texts: Vec<String> = texts.iter().map(|text| text.to_string()).collect();

        matching(dir, &patterns(&texts).unwrap()).unwrap().into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn patterns_choose_files_even_when_git_ignores_them() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        write(&dir, ".gitignore", "dist/\n");
        write(&dir, "dist/a.whl", "a");
        write(&dir, "dist/deep/b.whl", "b");
        write(&dir, "report.xml", "r");

        assert_eq!(names(&dir, &["dist/*.whl"]), ["dist/a.whl"]);
        assert_eq!(names(&dir, &["dist/**/*.whl", "*.xml"]), ["dist/a.whl", "dist/deep/b.whl", "report.xml"]);
        assert!(names(&dir, &[]).is_empty());

        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_returned() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        write(&dir, "secret/key", "secret");
        fs::create_dir(dir.join("work")).unwrap();
        std::os::unix::fs::symlink(dir.join("secret/key"), dir.join("work/key")).unwrap();
        std::os::unix::fs::symlink(dir.join("secret"), dir.join("work/folder")).unwrap();

        assert!(names(&dir.join("work"), &["**"]).is_empty());

        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_patch_never_reads_behind_a_link() {
        let root = private_dir(&std::env::temp_dir()).unwrap();

        write(&root, "home/key", "secret");
        write(&root, "work/deep/other", "other");
        std::os::unix::fs::symlink(root.join("home"), root.join("work/src")).unwrap();
        std::os::unix::fs::symlink(root.join("home/key"), root.join("work/deep/key")).unwrap();

        let files = ["src/key", "deep/key"].map(|path| ProjectFile {
            path: path.into(),
            ..ProjectFile::default()
        });
        let project = Project {
            files: files.to_vec(),
        };
        let none = patterns(&[]).unwrap();
        let text = patch(&root.join("work"), &project, &none, |_| Ok(b"old".to_vec())).unwrap().unwrap();

        assert!(text.contains("not in this patch: src/key") && text.contains("not in this patch: deep/key"), "{text}");
        assert!(!text.contains("secret"), "{text}");

        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_patch_never_waits_for_an_ignore_file() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let none = patterns(&[]).unwrap();
        let refused = || patch(&dir, &Project::default(), &none, |_| Ok(Vec::new())).is_err();

        write(&dir, "deep/a", "a");

        assert!(Command::new("mkfifo").arg(dir.join("deep/.gitignore")).status().unwrap().success());
        assert!(refused());

        fs::remove_file(dir.join("deep/.gitignore")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.join(".gitignore")).unwrap();
        assert!(refused());

        fs::remove_file(dir.join(".gitignore")).unwrap();
        fs::File::create(dir.join(".gitignore")).unwrap().set_len(MAX_TEXT + 1).unwrap();
        assert!(refused());

        fs::remove_file(dir.join(".gitignore")).unwrap();
        assert!(!refused());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn git_applies_the_patch() {
        let root = private_dir(&std::env::temp_dir()).unwrap();
        let (before, after) = (root.join("before"), root.join("after"));

        let old: [(&str, &[u8]); 7] = [
            (".gitignore", b"target/\n"),
            ("src/main.rs", b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n"),
            ("no newline", b"a\nb"),
            ("gone.txt", b"bye\n"),
            ("same.txt", b"same\n"),
            ("logo.png", b"\0\x01"),
            ("empty", b""),
        ];

        for (name, content) in old {
            write(&before, name, content);
            write(&after, name, content);
        }

        write(&after, "src/main.rs", "one\n2\nthree\nfour\nfive\nsix\nseven\neight\nnine\n");
        write(&after, "no newline", "a\nc");
        write(&after, "new/my file.txt", "hello\n");
        write(&after, "new/empty", "");
        write(&after, "logo.png", "\0\x02");
        write(&after, "target/out", "binary");
        write(&after, "report.xml", "returned");
        fs::remove_file(after.join("gone.txt")).unwrap();

        let files = old.map(|(name, content)| ProjectFile {
            path: name.into(),
            size: content.len() as u64,
            ..ProjectFile::default()
        });
        let project = Project {
            files: files.to_vec(),
        };
        let returned = patterns(&["*.xml".into()]).unwrap();
        let read = |file: &ProjectFile| Ok(fs::read(before.join(&file.path))?);
        let text = patch(&after, &project, &returned, read).unwrap().unwrap();

        assert!(text.starts_with("# changed, not in this patch: logo.png\n"), "{text}");
        assert!(!text.contains("target/out") && !text.contains("report.xml") && !text.contains("same.txt"), "{text}");

        write(&root, "changes.patch", &text);

        let applied = Command::new("git")
            .args(["-c", "core.autocrlf=false", "apply", "-v", "../changes.patch"])
            .current_dir(&before)
            .output()
            .unwrap();

        assert!(applied.status.success(), "{}\n{text}", String::from_utf8_lossy(&applied.stderr));

        for name in ["src/main.rs", "no newline", "new/my file.txt", "new/empty", "same.txt"] {
            assert_eq!(fs::read(before.join(name)).unwrap(), fs::read(after.join(name)).unwrap(), "{name}");
        }

        assert!(!before.join("gone.txt").exists());
        assert!(patch(&before, &Project { files: vec![] }, &patterns(&["**".into()]).unwrap(), read).unwrap().is_none());

        fs::remove_dir_all(root).unwrap();
    }
}
