use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wasmtime::Engine;

const TICK: Duration = Duration::from_millis(10);

#[derive(Default)]
struct State {
    running: usize,
    ended: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Waits until a task runs. Answers whether to go on.
    fn wanted(&self) -> bool {
        let state = self
            .changed
            .wait_while(self.lock(), |state| state.running == 0 && !state.ended)
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        !state.ended
    }
}

/// Moves the epoch of the engine while a task runs, and sleeps while none does.
pub struct Ticker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// Keeps the epoch moving until it is dropped.
pub struct Ticking<'a>(&'a Shared);

impl Drop for Ticking<'_> {
    fn drop(&mut self) {
        self.0.lock().running -= 1;
    }
}

impl Ticker {
    pub fn new(engine: Engine) -> Self {
        let shared = Arc::new(Shared::default());

        let thread = thread::spawn({
            let shared = shared.clone();

            move || {
                while shared.wanted() {
                    thread::sleep(TICK);
                    engine.increment_epoch();
                }
            }
        });

        Self {
            shared,
            thread: Some(thread),
        }
    }

    pub fn start(&self) -> Ticking<'_> {
        self.shared.lock().running += 1;
        self.shared.changed.notify_all();

        Ticking(&self.shared)
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.shared.lock().ended = true;
        self.shared.changed.notify_all();

        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
