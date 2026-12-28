use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

const FILE: &str = "settings.json";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Server,
    Agent,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Server {
    pub token: String,
    pub shared: bool,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Agent {
    pub address: String,
    pub token: String,
    /// Opens the screens of the cluster when an owner signed in.
    #[serde(default)]
    pub session: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    pub mode: Option<Mode>,
    pub server: Option<Server>,
    pub agent: Option<Agent>,
    /// Refuses the tools the owner of a cluster asks to install on this machine.
    #[serde(default)]
    pub no_remote_install: bool,
}

impl Settings {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE);

        if !path.is_file() {
            return Ok(Self::default());
        }

        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    /// Replaces the file in one step. Only the user can read it.
    pub fn save(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;

        let draft: PathBuf = dir.join(format!("{FILE}.new"));
        let _ = fs::remove_file(&draft);

        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);

        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

        let mut file = options.open(&draft)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        drop(file);

        fs::rename(&draft, dir.join(FILE))?;

        Ok(())
    }
}
