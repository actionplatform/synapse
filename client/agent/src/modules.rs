use std::sync::{Mutex, MutexGuard};

const KEPT: usize = 16;

/// The compiled modules used last, by digest. The most recent one is at the end.
pub struct Modules<T>(Mutex<Vec<(String, T)>>);

impl<T> Default for Modules<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Clone> Modules<T> {
    fn lock(&self) -> MutexGuard<'_, Vec<(String, T)>> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn get(&self, sha: &str) -> Option<T> {
        let mut kept = self.lock();
        let index = kept.iter().position(|(known, _)| known == sha)?;
        let entry = kept.remove(index);
        let module = entry.1.clone();

        kept.push(entry);

        Some(module)
    }

    pub fn keep(&self, sha: &str, module: T) {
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
    use super::*;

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
