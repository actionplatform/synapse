use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, TryLockError};
use std::time::Instant;

use synapse_core::state::Store;

use crate::metrics::Metrics;

/// The state of one cluster behind its own lock. Whoever holds it never asks for the state of another cluster.
pub struct Slot {
    store: Mutex<Store>,
    metrics: Arc<Metrics>,
}

/// The state of a cluster, for as long as one part of the server changes it.
pub struct Held<'a> {
    store: MutexGuard<'a, Store>,
    since: Instant,
    metrics: &'a Metrics,
}

impl Deref for Held<'_> {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.metrics.lock_hold.time(self.since.elapsed());
    }
}

impl Slot {
    fn new(store: Store, metrics: &Arc<Metrics>) -> Arc<Self> {
        Arc::new(Self {
            store: Mutex::new(store),
            metrics: metrics.clone(),
        })
    }

    pub fn lock(&self) -> Held<'_> {
        let asked = Instant::now();
        let store = self.store.lock().unwrap_or_else(PoisonError::into_inner);

        self.metrics.lock_wait.time(asked.elapsed());

        Held {
            store,
            since: Instant::now(),
            metrics: &self.metrics,
        }
    }

    pub fn locked(&self) -> bool {
        matches!(self.store.try_lock(), Err(TryLockError::WouldBlock))
    }
}

/// The clusters of the server. Nobody who holds a cluster asks for the list, which is locked for one look or one change.
pub struct Clusters {
    /// Holds no cluster, only what they share.
    common: Mutex<Store>,
    slots: RwLock<HashMap<String, Arc<Slot>>>,
    metrics: Arc<Metrics>,
}

impl Clusters {
    pub fn new(store: Store, metrics: Arc<Metrics>) -> Self {
        let common = store.beside();
        let slots = store.split().into_iter().map(|(id, store)| (id, Slot::new(store, &metrics))).collect();

        Self {
            common: Mutex::new(common),
            slots: RwLock::new(slots),
            metrics,
        }
    }

    fn common(&self) -> MutexGuard<'_, Store> {
        self.common.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn application_of(&self, digest: &str) -> Option<(String, String)> {
        self.common().application_of(digest)
    }

    /// The place of a cluster, known or new.
    pub fn slot(&self, id: &str) -> Arc<Slot> {
        let known = self.slots.read().unwrap_or_else(PoisonError::into_inner).get(id).cloned();

        if let Some(slot) = known {
            return slot;
        }

        let store = self.common().beside();
        let mut slots = self.slots.write().unwrap_or_else(PoisonError::into_inner);

        slots.entry(id.to_string()).or_insert_with(|| Slot::new(store, &self.metrics)).clone()
    }

    pub fn all(&self) -> Vec<(String, Arc<Slot>)> {
        let slots = self.slots.read().unwrap_or_else(PoisonError::into_inner);

        slots.iter().map(|(id, slot)| (id.clone(), slot.clone())).collect()
    }

    /// Takes out a cluster that keeps nothing. One that somebody is about to use stays.
    pub fn forget(&self, id: &str) {
        let mut slots = self.slots.write().unwrap_or_else(PoisonError::into_inner);

        let unused = |slot: &Arc<Slot>| Arc::strong_count(slot) == 1 && slot.lock().is_empty();

        if slots.get(id).is_some_and(unused) {
            slots.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use synapse_core::journal::Journal;
    use synapse_core::limits::Limits;
    use synapse_protocol::NewTask;

    use super::*;

    const PATIENCE: Duration = Duration::from_secs(30);

    fn clusters(limits: Limits) -> Arc<Clusters> {
        Arc::new(Clusters::new(Store::new(limits, Journal::default()), Arc::default()))
    }

    fn spec(job: &str) -> NewTask {
        NewTask {
            job_id: job.into(),
            command: Some("true".into()),
            ..NewTask::default()
        }
    }

    #[test]
    fn a_busy_cluster_does_not_stop_the_others() {
        let clusters = clusters(Limits::default());
        let busy = clusters.slot("busy");
        let held = busy.lock();
        let (done, wait) = mpsc::channel();
        let others = clusters.clone();

        let working = thread::spawn(move || {
            others.slot("other").lock().create_task("other", spec("job"), 0).unwrap();
            others.forget("other");
            others.forget("busy");
            done.send(others.all().len()).unwrap();
        });

        assert_eq!(wait.recv_timeout(PATIENCE), Ok(2));
        assert!(busy.locked());
        assert!(!clusters.slot("other").locked());

        drop(held);
        working.join().unwrap();
    }

    #[test]
    fn a_cluster_in_use_or_with_work_is_not_forgotten() {
        let clusters = clusters(Limits::default());
        let slot = clusters.slot("one");

        clusters.forget("one");

        assert_eq!(clusters.all().len(), 1);

        slot.lock().create_task("one", spec("job"), 0).unwrap();
        drop(slot);
        clusters.forget("one");

        assert_eq!(clusters.slot("one").lock().get("one").unwrap().tasks.len(), 1);

        drop(clusters.slot("empty"));
        clusters.forget("empty");

        assert_eq!(clusters.all().len(), 1);
    }

    #[test]
    fn work_that_arrives_while_empty_clusters_are_forgotten_is_kept() {
        const CLUSTERS: usize = 4;
        const ROUNDS: u64 = 300;

        let clusters = clusters(Limits {
            retention: Duration::ZERO,
            cluster_jobs: 10_000,
            cluster_tasks: 10_000,
            ..Limits::default()
        });
        let (done, wait) = mpsc::channel();

        for worker in 0..2 * CLUSTERS {
            let (clusters, done) = (clusters.clone(), done.clone());

            thread::spawn(move || {
                let id = format!("cluster {}", worker % CLUSTERS);

                let numbers: Vec<u64> = (0..ROUNDS)
                    .map(|round| {
                        let job = format!("{worker}-{round}");
                        let slot = clusters.slot(&id);
                        let mut store = slot.lock();
                        let (number, _) = store.create_task(&id, spec(&job), 0).unwrap();

                        store.cancel_job(&id, &job).unwrap();

                        number
                    })
                    .collect();

                done.send((id, numbers)).unwrap();
            });
        }

        drop(done);

        let mut numbers: HashMap<String, Vec<u64>> = HashMap::new();
        let deadline = Instant::now() + PATIENCE;

        while numbers.values().map(Vec::len).sum::<usize>() < 2 * CLUSTERS * ROUNDS as usize {
            assert!(Instant::now() < deadline, "the clusters wait for each other");

            for (id, slot) in clusters.all() {
                slot.lock().reap_cluster(&id);
                drop(slot);
                clusters.forget(&id);
            }

            for (id, given) in wait.try_iter() {
                numbers.entry(id).or_default().extend(given);
            }
        }

        for given in numbers.values_mut() {
            given.sort_unstable();

            assert!(given.iter().copied().eq(1..=2 * ROUNDS), "a number was lost or given twice");
        }
    }
}
