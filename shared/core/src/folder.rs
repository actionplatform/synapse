use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NUMBERS: AtomicU64 = AtomicU64::new(0);

/// Creates an empty folder for one test.
pub fn private_dir(parent: &Path) -> io::Result<PathBuf> {
    let number = NUMBERS.fetch_add(1, Ordering::Relaxed);
    let path = parent.join(format!("synapse-core-{}-{number}", std::process::id()));

    fs::create_dir(&path)?;

    Ok(path)
}
