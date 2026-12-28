use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;

const KEPT: usize = 16;

/// The compiled modules used last, by digest. The most recent one is at the end.
pub struct Modules<T> {
    kept: Mutex<Vec<(String, T)>>,
    /// One gate for each digest that is being compiled.
    making: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl<T> Default for Modules<T> {
    fn default() -> Self {
        Self {
            kept: Mutex::default(),
            making: Mutex::default(),
        }
    }
}

impl<T: Clone> Modules<T> {
    fn lock(&self) -> MutexGuard<'_, Vec<(String, T)>> {
        self.kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The module of `sha`. Callers that ask for it while it is being made wait for it instead of making it again.
    pub fn get_or_make(&self, sha: &str, make: impl FnOnce() -> Result<T>) -> Result<T> {
        if let Some(module) = self.get(sha) {
            return Ok(module);
        }

        let gate = self.making().entry(sha.to_string()).or_default().clone();
        let _turn = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(module) = self.get(sha) {
            return Ok(module);
        }

        let made = make().inspect(|module| self.keep(sha, module.clone()));

        self.making().remove(sha);

        made
    }

    fn making(&self) -> MutexGuard<'_, HashMap<String, Arc<Mutex<()>>>> {
        self.making.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn get(&self, sha: &str) -> Option<T> {
        let mut kept = self.lock();
        let index = kept.iter().position(|(known, _)| known == sha)?;
        let entry = kept.remove(index);
        let module = entry.1.clone();

        kept.push(entry);

        Some(module)
    }

    fn keep(&self, sha: &str, module: T) {
        let mut kept = self.lock();

        kept.retain(|(known, _)| known != sha);

        if kept.len() >= KEPT {
            kept.remove(0);
        }

        kept.push((sha.to_string(), module));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    use anyhow::bail;

    use super::*;

    #[test]
    fn a_module_asked_for_at_once_is_made_once() {
        let modules = Modules::default();
        let made = AtomicUsize::new(0);

        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let module = modules.get_or_make("sha", || {
                        thread::sleep(Duration::from_millis(50));

                        Ok(made.fetch_add(1, Ordering::Relaxed))
                    });

                    assert_eq!(module.unwrap(), 0);
                });
            }
        });

        assert_eq!(made.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_failure_is_not_kept() {
        let modules = Modules::default();

        assert!(modules.get_or_make("sha", || bail!("no module")).is_err());
        assert_eq!(modules.get_or_make("sha", || Ok(1)).unwrap(), 1);
    }

    #[test]
    fn only_the_modules_used_last_are_kept() {
        let modules = Modules::default();

        for number in 0..KEPT {
            modules.keep(&number.to_string(), number);
        }

        assert_eq!(modules.get("0"), Some(0));

        modules.keep("new", KEPT);

        assert_eq!(modules.get("0"), Some(0));
        assert_eq!(modules.get("1"), None);
        assert_eq!(modules.lock().len(), KEPT);
    }
}
