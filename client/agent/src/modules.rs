use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;

/// How much machine code is kept. The module used last is kept whatever its size.
const KEPT_BYTES: u64 = 256 << 20;

/// The compiled modules used last, by digest. The most recent one is at the end.
pub struct Modules<T> {
    kept: Mutex<Vec<(String, T)>>,
    size: fn(&T) -> u64,
    limit: u64,
    /// One gate for each digest that is being compiled.
    making: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl<T> Modules<T> {
    pub fn new(size: fn(&T) -> u64) -> Self {
        Self {
            kept: Mutex::default(),
            size,
            limit: KEPT_BYTES,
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
        kept.push((sha.to_string(), module));

        let mut total: u64 = kept.iter().map(|(_, module)| (self.size)(module)).sum();

        while total > self.limit && kept.len() > 1 {
            let (_, oldest) = kept.remove(0);

            total -= (self.size)(&oldest);
        }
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
        let modules = Modules::new(|_| 1);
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
        let modules = Modules::new(|_| 1);

        assert!(modules.get_or_make("sha", || bail!("no module")).is_err());
        assert_eq!(modules.get_or_make("sha", || Ok(1)).unwrap(), 1);
    }

    #[test]
    fn only_the_modules_used_last_are_kept() {
        let mut modules = Modules::new(|size| *size);

        modules.limit = 10;

        for (name, size) in [("one", 4), ("two", 5)] {
            modules.keep(name, size);
        }

        assert_eq!(modules.get("one"), Some(4));

        modules.keep("three", 6);

        assert_eq!(modules.get("two"), None);
        assert_eq!((modules.get("one"), modules.get("three")), (Some(4), Some(6)));

        modules.keep("large", 50);

        assert_eq!(modules.get("large"), Some(50));
        assert_eq!(modules.lock().len(), 1);
    }
}
