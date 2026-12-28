use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

const MAX_OUTPUT_BYTES: u64 = 1 << 30;
const MAX_WORK_DIRS: u32 = 10_000;
const MAX_DENIED: u32 = 16;

/// Creates a directory that only this user can open. A directory that already exists is never used.
/// Windows denies the name of a directory that is still being deleted, so a few denied names are skipped.
pub fn private_dir(parent: &Path) -> Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();

    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);

    let mut denied = 0;

    for number in 0..MAX_WORK_DIRS {
        let path = parent.join(format!("synapse-agent-{}-{number}", std::process::id()));

        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied && denied < MAX_DENIED => {
                denied += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }

    bail!("no free work directory in {}", parent.display())
}

/// The files a task left in its output directory. A link could point outside the sandbox, so it is refused.
pub fn outputs(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| anyhow!("bad output name"))?;
        let metadata = fs::symlink_metadata(entry.path())?;

        if metadata.is_symlink() {
            bail!("the output {name:?} is a link");
        }

        if !metadata.is_file() {
            continue;
        }

        if metadata.len() > MAX_OUTPUT_BYTES {
            bail!("the output {name:?} is too large");
        }

        files.push((name, entry.path()));
    }

    Ok(files)
}

#[cfg(test)]
mod tests {
    use synapse_runtime::{Limits, Outcome, Runtime, TaskSpec};

    use super::*;

    const LINK: &str = r#"(module
        (import "wasi_snapshot_preview1" "path_symlink"
            (func $link (param i32 i32 i32 i32 i32) (result i32)))
        (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "../secret")
        (data (i32.const 16) "stolen")
        (func (export "_start")
            (call $exit (call $link (i32.const 0) (i32.const 9) (i32.const 4) (i32.const 16) (i32.const 6)))))"#;

    #[test]
    fn work_directories_are_new_and_private() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let first = private_dir(&parent).unwrap();
        let second = private_dir(&parent).unwrap();

        assert_ne!(first, second);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o700);
        }

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn work_directories_are_created_while_others_are_deleted() {
        let parent = private_dir(&std::env::temp_dir()).unwrap();

        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let dir = private_dir(&parent).unwrap();

                        fs::write(dir.join("result.txt"), "ok").unwrap();
                        fs::remove_dir_all(dir).unwrap();
                    }
                });
            }
        });

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn only_regular_files_are_outputs() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        fs::write(dir.join("result.txt"), "ok").unwrap();
        fs::create_dir(dir.join("folder")).unwrap();

        let names: Vec<String> = outputs(&dir).unwrap().into_iter().map(|(name, _)| name).collect();

        assert_eq!(names, ["result.txt"]);

        fs::File::create(dir.join("huge")).unwrap().set_len(MAX_OUTPUT_BYTES + 1).unwrap();

        assert!(outputs(&dir).is_err());

        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_task_cannot_send_a_file_from_outside_its_directory() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let spec = TaskSpec {
            args: Vec::new(),
            input_dir: dir.join("in"),
            output_dir: dir.join("out"),
            limits: Limits::default(),
            signal: Default::default(),
            lost: Default::default(),
        };

        fs::create_dir(&spec.input_dir).unwrap();
        fs::create_dir(&spec.output_dir).unwrap();
        fs::write(dir.join("secret"), "secret").unwrap();

        let runtime = Runtime::new().unwrap();
        let module = runtime.compile(LINK.as_bytes()).unwrap();
        let report = runtime.run(&module, &spec).unwrap();

        assert_eq!(report.outcome, Outcome::Completed);
        assert_eq!(fs::read(spec.output_dir.join("stolen")).unwrap(), b"secret");
        assert!(outputs(&spec.output_dir).is_err());

        fs::remove_dir_all(dir).unwrap();
    }
}
