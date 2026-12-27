use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 40;
const MIN_CPU_MILLIS: u64 = 100;

/// What an application may do with its key. An absent limit leaves it to the machines.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    /// Longest time limit of a task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_secs: Option<u64>,
    /// Thousandths of a CPU that one task may use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cpu_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_mb: Option<u64>,
    /// Tasks that run at once. The others wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tasks: Option<usize>,
    /// Seconds of one CPU that its tasks may use in a day, which starts at midnight UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_cpu_secs: Option<u64>,
    /// Lets commands run outside a container, with the rights of the user of the machine.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_containers: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct NewApplication {
    pub name: String,
    #[serde(default)]
    pub rules: Rules,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ApplicationInfo {
    pub name: String,
    pub rules: Rules,
    pub created_ms: u64,
    pub running: usize,
    /// Seconds of one CPU used since midnight UTC.
    pub cpu_secs_today: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct CreatedApplication {
    /// The key. The server keeps only its digest and never shows it again.
    pub key: String,
    pub application: ApplicationInfo,
}

pub fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && name.starts_with(|letter: char| letter.is_ascii_alphanumeric())
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

impl Rules {
    pub fn check(&self) -> Result<()> {
        let positive = [self.max_secs, self.max_memory_mb, self.max_tasks.map(|tasks| tasks as u64), self.daily_cpu_secs];

        ensure!(!positive.contains(&Some(0)), "a limit must be greater than zero");
        ensure!(self.max_cpu_millis.is_none_or(|millis| millis >= MIN_CPU_MILLIS), "the CPU limit must be at least 0.1 cores");

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_fits_in_a_path_and_a_folder() {
        for name in ["ci", "Build-1", "a_b"] {
            assert!(valid_name(name), "{name}");
        }

        for name in ["", "-ci", "a b", "a.b", "a/b", "caf\u{e9}", &"x".repeat(41)] {
            assert!(!valid_name(name), "{name}");
        }
    }

    #[test]
    fn a_limit_of_zero_is_refused() {
        let zero = Rules {
            max_tasks: Some(0),
            ..Rules::default()
        };
        let slow = Rules {
            max_cpu_millis: Some(99),
            ..Rules::default()
        };

        assert!(Rules::default().check().is_ok());
        assert!(zero.check().is_err());
        assert!(slow.check().is_err());
    }
}
