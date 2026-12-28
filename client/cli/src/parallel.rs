use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use anyhow::{anyhow, Result};

/// Runs `work` on each item, `limit` at a time, and answers in the order of the items. An error starts no more of them.
pub fn each<T: Sync, R: Send>(items: &[T], limit: usize, work: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);

    let worker = || -> Result<Vec<(usize, R)>> {
        let mut done = Vec::new();

        while !stopped.load(Ordering::Relaxed) {
            let index = next.fetch_add(1, Ordering::Relaxed);

            let Some(item) = items.get(index) else {
                break;
            };

            let answer = work(item).inspect_err(|_| stopped.store(true, Ordering::Relaxed))?;

            done.push((index, answer));
        }

        Ok(done)
    };

    let mut done = thread::scope(|scope| {
        let workers: Vec<_> = (0..limit.clamp(1, items.len().max(1))).map(|_| scope.spawn(&worker)).collect();
        let mut all = Vec::new();

        for worker in workers {
            all.extend(worker.join().map_err(|_| anyhow!("a transfer stopped"))??);
        }

        anyhow::Ok(all)
    })?;

    done.sort_by_key(|(index, _)| *index);

    Ok(done.into_iter().map(|(_, answer)| answer).collect())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn keeps_the_order_and_the_limit() {
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let items: Vec<usize> = (0..20).collect();

        let answers = each(&items, 4, |item| {
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(5));
            running.fetch_sub(1, Ordering::SeqCst);

            Ok(item * 2)
        })
        .unwrap();

        assert_eq!(answers, items.iter().map(|item| item * 2).collect::<Vec<_>>());
        assert!((2..=4).contains(&most.load(Ordering::SeqCst)));
    }

    #[test]
    fn an_error_stops_the_rest() {
        let started = AtomicUsize::new(0);
        let items = [(); 100];

        let answer = each(&items, 1, |_| {
            started.fetch_add(1, Ordering::SeqCst);

            Err::<(), _>(anyhow!("no"))
        });

        assert!(answer.is_err());
        assert_eq!(started.load(Ordering::SeqCst), 1);
    }
}
