use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use walkdir::WalkDir;

use crate::leftovers::remove;
use crate::project;
use crate::shell::CACHE_DIR;
use crate::usage::disk;

const LIMIT_BYTES: u64 = 20 << 30;
const TRIM_EVERY: Duration = Duration::from_secs(3600);
/// With less free disk than `SHORT_BYTES` the caches are looked at this often.
const TRIM_SHORT: Duration = Duration::from_secs(300);
const SHORT_BYTES: u64 = 2 << 30;
/// The caches of a cluster that this machine left are deleted when nothing used them for so long.
const LEFT: Duration = Duration::from_secs(30 * 24 * 3600);
/// The folder of a cluster with the files of its projects.
const PROJECTS: &str = "files";
const VARIABLE: &str = "SYNAPSE_CACHE";
/// The file whose time is the last use of a cache. It holds the image of the container that used it.
const MARK: &str = "used";
const DATA: &str = "data";
const TRASH: &str = "trash";
/// Enough of the id of a cluster to tell its folder apart. Windows links nothing below a long path.
const CLUSTER_CHARS: usize = 12;

/// Where package managers keep what they download. Each reads its own variable.
const TOOLS: [(&str, &str); 6] = [
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("npm_config_cache", "npm"),
    ("YARN_CACHE_FOLDER", "yarn"),
    ("GOCACHE", "go-build"),
    ("GOMODCACHE", "go-mod"),
];

/// The folder in `root` with the caches of a cluster. One that has the whole id as its name is renamed.
pub fn place(root: &Path, cluster: &str) -> PathBuf {
    let short = root.join(cluster.get(..CLUSTER_CHARS).unwrap_or(cluster));
    let long = root.join(cluster);

    if long != short && !short.exists() {
        let _ = fs::rename(long, &short);
    }

    short
}

/// The folder for the files of projects: the one that stays, or the one of this run when that cannot be written.
pub fn projects(cluster: &Path, run: &Path) -> PathBuf {
    let kept = cluster.join(PROJECTS);
    let probe = kept.join(format!("part-{}", std::process::id()));

    match private(&kept).and_then(|()| fs::write(&probe, "")).and_then(|()| fs::remove_file(probe)) {
        Ok(()) => kept,
        Err(_) => run.join(PROJECTS),
    }
}

/// What a cache that holds `held` bytes may take: never more than half of the disk that is free without it.
pub fn share(limit: u64, free: Option<u64>, held: u64) -> u64 {
    free.map_or(limit, |free| limit.min(free.saturating_add(held) / 2))
}

pub fn unused_for(used: SystemTime, age: Duration) -> bool {
    used.elapsed().is_ok_and(|elapsed| elapsed >= age)
}

#[derive(Default)]
struct Use {
    /// How many tasks have each cache open.
    open: HashMap<PathBuf, usize>,
    trimmed: Option<Instant>,
    /// The size of each cache, with the last use it was measured after.
    sizes: HashMap<PathBuf, (SystemTime, u64)>,
}

struct Shared {
    dir: PathBuf,
    limit: u64,
    used: Mutex<Use>,
}

/// The folders of one cluster on this machine that stay between tasks.
///
/// A container never shares a cache with commands that run outside one, because what it leaves would run with the rights
/// of the user of the machine.
pub struct Caches(Arc<Shared>);

/// A cache that a task has open. It is not deleted before the task drops it.
pub struct Cache {
    shared: Arc<Shared>,
    folder: PathBuf,
    data: PathBuf,
    image: Option<String>,
}

fn list(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// Every cache of a cluster with the time of its last use, the oldest first.
fn folders(cluster: &Path) -> Vec<(SystemTime, PathBuf)> {
    let mut folders: Vec<_> = list(cluster)
        .into_iter()
        .filter(|kind| !kind.ends_with(TRASH) && !kind.ends_with(PROJECTS))
        .flat_map(|kind| list(&kind))
        .filter_map(|folder| Some((fs::metadata(folder.join(MARK)).ok()?.modified().ok()?, folder)))
        .collect();

    folders.sort();

    folders
}

impl Shared {
    fn used(&self) -> MutexGuard<'_, Use> {
        self.used.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The size of a cache, which is measured again only after a task used it.
    fn measured(&self, used: SystemTime, folder: &Path) -> u64 {
        let known = self.used().sizes.get(folder).copied();

        if let Some((_, size)) = known.filter(|(measured, _)| *measured == used) {
            return size;
        }

        let size = size(folder);
        let mut state = self.used();

        if state.open.contains_key(folder) {
            state.sizes.remove(folder);
        } else {
            state.sizes.insert(folder.to_path_buf(), (used, size));
        }

        size
    }

    /// Deletes what the other clusters of this machine no longer use. Answers the size of the rest.
    fn elsewhere(&self) -> u64 {
        let mut total = 0;

        for cluster in self.dir.parent().map(list).unwrap_or_default() {
            if cluster == self.dir {
                continue;
            }

            for (used, folder) in folders(&cluster) {
                total += if unused_for(used, LEFT) { destroy(&folder) } else { self.measured(used, &folder) };
            }

            project::forget(&cluster.join(PROJECTS), LEFT);
        }

        total
    }

    /// Moves a cache out of the way, unless a task has it open. Answers where it went.
    fn discard(&self, folder: &Path, number: usize) -> Option<PathBuf> {
        let used = self.used();

        if used.open.contains_key(folder) {
            return None;
        }

        let trash = self.dir.join(TRASH);
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();

        let place = trash.join(format!("{stamp}-{number}"));

        fs::create_dir_all(&trash).and_then(|()| fs::rename(folder, &place)).ok()?;

        Some(place)
    }

    /// Deletes the caches used longest ago until the rest fits. What cannot be deleted takes at most half of the limit.
    fn trim(&self) {
        let trash = self.dir.join(TRASH);

        for entry in fs::read_dir(&trash).into_iter().flatten().flatten() {
            destroy(&entry.path());
        }

        let elsewhere = self.elsewhere();
        let folders: Vec<_> =
            folders(&self.dir).into_iter().map(|(used, folder)| (self.measured(used, &folder), folder)).collect();
        let mut total: u64 = folders.iter().map(|(size, _)| size).sum();

        self.used().sizes.retain(|folder, _| folder.exists());

        let whole = share(self.limit, disk(&self.dir).map(|(free, _)| free), total + elsewhere);
        let own = whole.saturating_sub(elsewhere).max(whole / 4);
        let limit = own.saturating_sub(size(&trash)).max(own / 2);

        for (number, (size, folder)) in folders.iter().enumerate() {
            if total <= limit {
                break;
            }

            if let Some(place) = self.discard(folder, number) {
                total = total.saturating_sub(*size) + destroy(&place);
            }
        }

        let _ = fs::remove_dir(trash);
    }

    fn trim_is_due(&self) -> bool {
        let short = disk(&self.dir).is_some_and(|(free, _)| free < SHORT_BYTES);
        let pause = if short { TRIM_SHORT } else { TRIM_EVERY };
        let mut used = self.used();

        if used.trimmed.is_some_and(|last| last.elapsed() < pause) {
            return false;
        }

        used.trimmed = Some(Instant::now());

        true
    }
}

/// Deletes a cache and answers the bytes that stay.
fn destroy(folder: &Path) -> u64 {
    let mark = folder.join(MARK);
    let image = fs::read_to_string(&mark).unwrap_or_default();

    let Err(error) = remove(folder, Some(&image)) else {
        return 0;
    };

    tracing::warn!("files of a cache stay in {}: {error}", folder.display());

    let _ = fs::write(mark, image);

    size(folder)
}

fn size(folder: &Path) -> u64 {
    WalkDir::new(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
        .sum()
}

fn private(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();

    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);

    builder.recursive(true).create(dir)
}

impl Caches {
    pub fn new(dir: PathBuf) -> Self {
        Self(Arc::new(Shared {
            dir,
            limit: LIMIT_BYTES,
            used: Mutex::default(),
        }))
    }

    /// Opens a cache, which is empty the first time, for a command or for a container of `image`.
    pub fn open(&self, name: &str, image: Option<&str>) -> Result<Cache> {
        let folder = self.0.dir.join(if image.is_some() { "containers" } else { "commands" }).join(name.to_ascii_lowercase());
        let data = folder.join(DATA);
        let mut used = self.0.used();

        private(&data).and_then(|()| fs::write(folder.join(MARK), image.unwrap_or_default())).context("cannot open the cache")?;

        *used.open.entry(folder.clone()).or_default() += 1;

        Ok(Cache {
            shared: self.0.clone(),
            folder,
            data,
            image: image.map(str::to_string),
        })
    }
}

impl Cache {
    pub fn dir(&self) -> &Path {
        &self.data
    }

    /// Tells the command where the cache is, and package managers too, unless the task already does.
    pub fn fill(&self, variables: &mut BTreeMap<String, String>) {
        let place = |folder: &str| match self.image.is_some() {
            true => format!("{CACHE_DIR}/{folder}"),
            false => self.data.join(folder).display().to_string(),
        };
        let root = if self.image.is_some() { CACHE_DIR.to_string() } else { self.data.display().to_string() };

        variables.insert(VARIABLE.into(), root);

        for (name, folder) in TOOLS {
            variables.entry(name.into()).or_insert_with(|| place(folder));
        }
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        let _ = fs::write(self.folder.join(MARK), self.image.as_deref().unwrap_or_default());

        {
            let mut used = self.shared.used();

            if let Some(count) = used.open.get_mut(&self.folder) {
                *count -= 1;
            }

            used.open.retain(|_, count| *count > 0);
        }

        if self.shared.trim_is_due() {
            let shared = self.shared.clone();

            thread::spawn(move || shared.trim());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_a_cluster_is_short_and_keeps_what_it_had() {
        let root = std::env::temp_dir().join(format!("synapse-place-{}", std::process::id()));
        let cluster = "0123456789abcdef".repeat(4);

        fs::create_dir_all(root.join(&cluster)).unwrap();
        fs::write(root.join(&cluster).join("kept"), "").unwrap();

        let folder = place(&root, &cluster);

        assert_eq!(folder, root.join("0123456789ab"));
        assert!(folder.join("kept").exists());
        assert_eq!(place(&root, &cluster), folder);

        fs::remove_dir_all(root).unwrap();
    }
    use crate::files::private_dir;

    fn caches(dir: &Path, limit: u64) -> Caches {
        let used = Use {
            trimmed: Some(Instant::now()),
            ..Use::default()
        };

        Caches(Arc::new(Shared {
            dir: dir.join("cache"),
            limit,
            used: Mutex::new(used),
        }))
    }

    #[test]
    fn a_cache_stays_between_tasks_and_a_container_has_its_own() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 100);

        fs::write(caches.open("cargo", None).unwrap().dir().join("a"), "kept").unwrap();

        assert_eq!(fs::read_to_string(caches.open("cargo", None).unwrap().dir().join("a")).unwrap(), "kept");
        assert!(!caches.open("cargo", Some("alpine")).unwrap().dir().join("a").exists());
        assert!(!caches.open("npm", None).unwrap().dir().join("a").exists());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_cache_used_longest_ago_goes_first_and_an_open_one_stays() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 6);

        for (age, name) in ["busy", "old", "new"].into_iter().enumerate() {
            let cache = caches.open(name, None).unwrap();
            let folder = cache.folder.clone();

            fs::write(cache.dir().join("a"), if name == "new" { "x" } else { "four" }).unwrap();
            drop(cache);

            let time = SystemTime::now() - Duration::from_secs(100 - age as u64);

            fs::File::options().append(true).open(folder.join(MARK)).unwrap().set_modified(time).unwrap();
        }

        let folder = |name: &str| dir.join("cache").join("commands").join(name);

        caches.0.used().open.insert(folder("busy"), 1);
        caches.0.trim();

        assert!(folder("busy").exists());
        assert!(!folder("old").exists());
        assert!(folder("new").exists());
        assert!(!dir.join("cache").join(TRASH).exists());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn caches_take_at_most_half_of_the_free_disk() {
        assert_eq!(share(20, None, 0), 20);
        assert_eq!(share(20, Some(100), 0), 20);
        assert_eq!(share(20, Some(6), 10), 8);
    }

    #[test]
    fn another_cluster_counts_and_loses_what_it_left() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 8);
        let left = |name: &str, age: Duration| {
            let folder = dir.join("other").join("commands").join(name);

            fs::create_dir_all(folder.join(DATA)).unwrap();
            fs::write(folder.join(DATA).join("a"), "sixsix").unwrap();
            fs::write(folder.join(MARK), "").unwrap();
            fs::File::options().append(true).open(folder.join(MARK)).unwrap().set_modified(SystemTime::now() - age).unwrap();

            folder
        };
        let (old, recent) = (left("old", LEFT * 2), left("recent", Duration::ZERO));

        fs::write(caches.open("own", None).unwrap().dir().join("a"), "four").unwrap();
        caches.0.trim();

        assert!(!old.exists());
        assert!(recent.exists());
        assert!(!dir.join("cache").join("commands").join("own").exists());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_cache_remembers_the_image_of_its_container() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 100);
        let cache = caches.open("web", Some("alpine:3")).unwrap();
        let mark = cache.folder.join(MARK);

        assert_eq!(fs::read_to_string(&mark).unwrap(), "alpine:3");

        drop(cache);

        assert_eq!(fs::read_to_string(&mark).unwrap(), "alpine:3");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_an_earlier_trim_left_goes_first() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 6);
        let left = dir.join("cache").join(TRASH).join("1-0").join(DATA);

        fs::create_dir_all(&left).unwrap();
        fs::write(left.join("a"), "five!").unwrap();
        fs::write(caches.open("kept", None).unwrap().dir().join("a"), "four").unwrap();

        caches.0.trim();

        assert!(!dir.join("cache").join(TRASH).exists());
        assert!(dir.join("cache").join("commands").join("kept").exists());

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn package_managers_find_the_cache_unless_the_task_says_otherwise() {
        let dir = private_dir(&std::env::temp_dir()).unwrap();
        let caches = caches(&dir, 100);
        let mut variables = BTreeMap::from([("UV_CACHE_DIR".to_string(), "/mine".to_string())]);

        caches.open("web", Some("alpine")).unwrap().fill(&mut variables);

        assert_eq!(variables["SYNAPSE_CACHE"], "/cache");
        assert_eq!(variables["npm_config_cache"], "/cache/npm");
        assert_eq!(variables["UV_CACHE_DIR"], "/mine");

        let cache = caches.open("web", None).unwrap();
        let mut variables = BTreeMap::new();

        cache.fill(&mut variables);

        assert_eq!(variables["SYNAPSE_CACHE"], cache.dir().display().to_string());
        assert_eq!(variables["PIP_CACHE_DIR"], cache.dir().join("pip").display().to_string());

        drop(cache);
        fs::remove_dir_all(dir).unwrap();
    }
}
