use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::docker::succeeds;
use crate::shell::hide;

const PAUSE: Duration = Duration::from_millis(100);
const CONTAINER_LIMIT: Duration = Duration::from_secs(60);
/// Where the container that deletes finds the folder.
const INSIDE: &str = "/leftovers";

/// Deletes a folder with all it holds. On Linux the files that a container made belong to the user of that container, so
/// what this user cannot delete goes through a container of the same `image`.
pub fn remove(folder: &Path, image: Option<&str>) -> io::Result<()> {
    if delete(folder).is_ok() {
        return Ok(());
    }

    thread::sleep(PAUSE);
    unlock(folder);

    let Err(error) = delete(folder) else {
        return Ok(());
    };

    let Some(image) = image.filter(|image| !image.is_empty() && !image.starts_with('-')) else {
        return Err(error);
    };

    succeeds(&mut inside(folder, image)?, CONTAINER_LIMIT);

    delete(folder)
}

fn delete(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && !folder.exists() => Ok(()),
        answer => answer,
    }
}

/// Lets this user change the folders it owns. Some tools, such as Go, make theirs read-only.
#[cfg(unix)]
fn unlock(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let Ok(metadata) = fs::symlink_metadata(folder) else {
        return;
    };

    if !metadata.is_dir() {
        return;
    }

    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(metadata.permissions().mode() | 0o700));

    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        unlock(&entry.path());
    }
}

#[cfg(not(unix))]
fn unlock(_folder: &Path) {}

/// Deletes what is in the folder as the root user of a container, which has nothing else of this machine.
fn inside(folder: &Path, image: &str) -> io::Result<Command> {
    let mut command = Command::new("docker");
    hide(&mut command);

    command
        .env_remove("SYNAPSE_TOKEN")
        .args(["run", "--rm", "--pull", "never", "--network", "none", "--log-driver", "none", "--user", "0"])
        .args(["--entrypoint", "rm", "-v"])
        .arg(format!("{}:{INSIDE}", folder.display()))
        .args([image, "-rf", "--"]);

    for entry in fs::read_dir(folder)? {
        command.arg(Path::new(INSIDE).join(entry?.file_name()));
    }

    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::private_dir;

    #[test]
    fn a_folder_that_is_gone_is_deleted() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        fs::write(dir.join("a"), "").unwrap();

        assert!(remove(&dir, None).is_ok());
        assert!(!dir.exists());
        assert!(remove(&dir, None).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folders_are_deleted_and_links_are_not_followed() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let parent = private_dir(&std::env::temp_dir()).unwrap();
        let (dir, outside) = (parent.join("dir"), parent.join("outside"));
        let locked = |path: &Path| fs::set_permissions(path, fs::Permissions::from_mode(0o500)).unwrap();

        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(dir.join("a/b/c"), "").unwrap();
        symlink(&outside, dir.join("a/link")).unwrap();

        for path in [dir.join("a/b"), dir.join("a"), outside.clone()] {
            locked(&path);
        }

        remove(&dir, None).unwrap();

        assert!(!dir.exists());
        assert_eq!(fs::metadata(&outside).unwrap().permissions().mode() & 0o777, 0o500);

        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn a_container_deletes_only_what_is_in_the_folder() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();

        fs::create_dir(dir.join("work")).unwrap();

        let command = inside(&dir, "alpine").unwrap();
        let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy().replace('\\', "/")).collect();

        assert_eq!(args[args.len() - 4..], ["alpine", "-rf", "--", "/leftovers/work"]);
        assert!(args.windows(2).any(|pair| pair == ["--network", "none"]));

        fs::remove_dir_all(dir).unwrap();
    }
}
