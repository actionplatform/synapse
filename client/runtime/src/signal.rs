use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How long a task outlives the start of a pause.
pub const MAX_HOLD: Duration = Duration::from_secs(60);
const MAX_REST: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
struct State {
    paused: bool,
    stopped: bool,
    pauses: u64,
    called: bool,
    pace: Option<u64>,
}

/// Pauses or stops the tasks that share it, while they run.
#[derive(Debug, Default)]
pub struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

impl Signal {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_paused(&self, paused: bool) {
        let mut state = self.lock();

        if paused && !state.paused {
            state.pauses += 1;
        }

        state.paused = paused;
        drop(state);

        self.changed.notify_all();
    }

    pub fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    /// The number of the current pause, which tells it from an earlier one.
    pub fn pause(&self) -> Option<u64> {
        let state = self.lock();

        state.paused.then_some(state.pauses)
    }

    pub fn stopped(&self) -> bool {
        self.lock().stopped
    }

    /// Limits each task to so many thousandths of a core.
    pub fn set_pace(&self, millis: Option<u64>) {
        self.lock().pace = millis;
    }

    pub fn pace(&self) -> Option<u64> {
        self.lock().pace
    }

    /// Waits as long as a task that kept one core busy for `worked` has to rest to stay within its pace.
    pub fn rest(&self, worked: Duration) {
        let state = self.lock();

        let Some(pace) = state.pace.filter(|pace| (1..1000).contains(pace)) else {
            return;
        };

        let rest = worked.mul_f64((1000 - pace) as f64 / pace as f64).min(MAX_REST);
        let _ = self.changed.wait_timeout_while(state, rest, |state| !state.stopped);
    }

    /// Waits for `time`, or until a stop.
    pub fn idle(&self, time: Duration) {
        let _ = self.changed.wait_timeout_while(self.lock(), time, |state| !state.stopped);
    }

    /// Waits until a stop.
    pub fn until_stop(&self) {
        let _ = self.changed.wait_while(self.lock(), |state| !state.stopped);
    }

    /// Waits for `time`, or until a stop, or until the current pause is no longer the `known` one.
    pub fn until_pause(&self, known: Option<u64>, time: Duration) {
        let same = |state: &mut State| !state.stopped && state.paused.then_some(state.pauses) == known;

        let _ = self.changed.wait_timeout_while(self.lock(), time, same);
    }

    /// Ends the wait of `until_call`, now or when it starts.
    pub fn call(&self) {
        self.lock().called = true;
        self.changed.notify_all();
    }

    /// Waits for `time`, or until a call or a stop. Answers whether to go on.
    pub fn until_call(&self, time: Duration) -> bool {
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.lock(), time, |state| !state.called && !state.stopped)
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        state.called = false;

        !state.stopped
    }

    /// Waits while paused. Answers whether to go on: a stop or a long pause ends the task.
    pub fn hold(&self) -> bool {
        self.wait(MAX_HOLD)
    }

    pub fn wait(&self, limit: Duration) -> bool {
        let state = self.lock();

        let (state, _) = self
            .changed
            .wait_timeout_while(state, limit, |state| state.paused && !state.stopped)
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        !state.paused && !state.stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn goes_on_after_a_pause_and_ends_after_a_stop() {
        let signal = Arc::new(Signal::default());

        assert!(signal.hold());

        signal.set_paused(true);
        assert!(!signal.wait(Duration::from_millis(10)));

        let waiting = thread::spawn({
            let signal = signal.clone();
            move || signal.hold()
        });

        signal.set_paused(false);
        assert!(waiting.join().unwrap());

        signal.stop();
        assert!(!signal.hold());
    }

    #[test]
    fn a_stop_ends_an_idle_wait() {
        let signal = Arc::new(Signal::default());
        let started = Instant::now();

        signal.idle(Duration::from_millis(50));
        assert!(started.elapsed() >= Duration::from_millis(50));

        let waiting = thread::spawn({
            let signal = signal.clone();
            move || signal.idle(Duration::from_secs(60))
        });

        signal.stop();
        waiting.join().unwrap();

        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_call_and_a_pause_end_the_waits_for_them() {
        let signal = Arc::new(Signal::default());
        let started = Instant::now();

        signal.call();
        assert!(signal.until_call(Duration::from_secs(60)));

        let waiting = thread::spawn({
            let signal = signal.clone();
            move || signal.until_pause(None, Duration::from_secs(60))
        });

        signal.set_paused(true);
        waiting.join().unwrap();
        signal.until_pause(None, Duration::from_secs(60));

        assert!(started.elapsed() < Duration::from_secs(30));

        let idle = Instant::now();

        assert!(signal.until_call(Duration::from_millis(50)));
        assert!(idle.elapsed() >= Duration::from_millis(50));

        signal.stop();
        signal.until_stop();
        assert!(!signal.until_call(Duration::from_secs(60)));
    }

    #[test]
    fn rests_in_proportion_to_the_pace() {
        let signal = Signal::default();
        let rested = |worked| {
            let started = Instant::now();
            signal.rest(Duration::from_millis(worked));

            started.elapsed()
        };

        assert!(rested(10_000) < Duration::from_secs(1));

        signal.set_pace(Some(250));
        assert!(rested(50) >= Duration::from_millis(150));

        signal.set_pace(Some(1000));
        assert!(rested(10_000) < Duration::from_secs(1));
    }
}
