mod quota;
mod signal;

use std::future::Future;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub use wasmtime::Module;
use wasmtime::{Config, Engine, Linker, Store, StoreLimits, StoreLimitsBuilder, Trap};
use wasmtime::{Error, Result};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::{FsPerms, I32Exit, WasiCtxBuilder};

use quota::Quota;
pub use signal::{Signal, MAX_HOLD};

const EPOCH_TICK: Duration = Duration::from_millis(10);
const CHECK_TICKS: u64 = 10;
const CHECK_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct Limits {
    pub memory_bytes: usize,
    pub fuel: u64,
    pub timeout: Duration,
    /// What the task may keep in its output directory.
    pub output_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 512 * 1024 * 1024,
            fuel: u64::MAX / 2,
            timeout: Duration::from_secs(300),
            output_bytes: 4 << 30,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskSpec {
    pub args: Vec<String>,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    pub limits: Limits,
    pub signal: Arc<Signal>,
    /// Set when the result no longer matters, which ends the task.
    pub lost: Arc<AtomicBool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Exited(i32),
    OutOfFuel,
    OutOfDisk,
    TimedOut,
    Stopped,
    Cancelled,
    Trapped(String),
}

#[derive(Debug, Clone)]
pub struct Report {
    pub outcome: Outcome,
    pub fuel_used: u64,
    pub elapsed: Duration,
}

type Executor = tokio::runtime::Runtime;

struct State {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

pub struct Runtime {
    engine: Engine,
    linker: Linker<State>,
    /// The executors that no task is using.
    executors: Mutex<Vec<Executor>>,
    stop: Arc<AtomicBool>,
    ticker: Option<JoinHandle<()>>,
}

impl Runtime {
    pub fn new() -> Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.epoch_interruption(true);
        config.relaxed_simd_deterministic(true);

        if cfg!(target_os = "android") {
            config.signals_based_traps(false);
            config.memory_guard_size(0);
            config.memory_reservation(0);
        }

        let engine = Engine::new(&config)?;
        let mut linker: Linker<State> = Linker::new(&engine);
        p1::add_to_linker_async(&mut linker, |state: &mut State| &mut state.wasi)?;

        let stop = Arc::new(AtomicBool::new(false));

        let ticker = {
            let engine = engine.clone();
            let stop = stop.clone();

            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(EPOCH_TICK);
                    engine.increment_epoch();
                }
            })
        };

        Ok(Self {
            engine,
            linker,
            executors: Mutex::default(),
            stop,
            ticker: Some(ticker),
        })
    }

    fn executors(&self) -> MutexGuard<'_, Vec<Executor>> {
        self.executors.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn compile(&self, wasm: &[u8]) -> Result<Module> {
        Module::new(&self.engine, wasm)
    }

    pub fn run(&self, module: &Module, spec: &TaskSpec) -> Result<Report> {
        let mut builder = WasiCtxBuilder::new();
        builder.args(&spec.args);
        builder
            .preopened_dir(&spec.input_dir, "/in", FsPerms::ReadOnly)
            .map_err(|error| Error::msg(format!("preopen {}: {error}", spec.input_dir.display())))?;
        builder
            .preopened_dir(&spec.output_dir, "/out", FsPerms::ReadWrite)
            .map_err(|error| Error::msg(format!("preopen {}: {error}", spec.output_dir.display())))?;

        let limits = StoreLimitsBuilder::new()
            .memory_size(spec.limits.memory_bytes)
            .instances(1)
            .memories(1)
            .tables(10)
            .trap_on_grow_failure(true)
            .build();

        let mut store = Store::new(
            &self.engine,
            State {
                wasi: builder.build_p1(),
                limits,
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(spec.limits.fuel)?;

        store.epoch_deadline_async_yield_and_update(CHECK_TICKS);
        store.set_epoch_deadline(CHECK_TICKS);

        let idle = self.executors().pop();
        let executor = match idle {
            Some(executor) => executor,
            None => tokio::runtime::Builder::new_current_thread().enable_time().build()?,
        };
        let started = Instant::now();

        let finished = executor.block_on(supervise(
            async {
                let instance = self.linker.instantiate_async(&mut store, module).await?;
                let start = instance.get_typed_func::<(), ()>(&mut store, "_start")?;

                start.call_async(&mut store, ()).await
            },
            started,
            spec.limits.timeout,
            &spec.signal,
            &spec.lost,
            Quota::new(&spec.output_dir, spec.limits.output_bytes),
        ));

        let elapsed = started.elapsed();

        self.executors().push(executor);

        let fuel_used = spec.limits.fuel.saturating_sub(store.get_fuel().unwrap_or(0));

        let outcome = match finished {
            Ok(Ok(())) => Outcome::Completed,
            Ok(Err(error)) => classify(&error),
            Err(interrupted) => interrupted,
        };

        Ok(Report {
            outcome,
            fuel_used,
            elapsed,
        })
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);

        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
    }
}

async fn supervise<T>(
    task: impl Future<Output = T>,
    started: Instant,
    mut limit: Duration,
    signal: &Signal,
    lost: &AtomicBool,
    mut quota: Quota<'_>,
) -> std::result::Result<T, Outcome> {
    let mut task = pin!(task);

    loop {
        let left = limit.saturating_sub(started.elapsed());
        let turn = Instant::now();

        if let Ok(output) = tokio::time::timeout(left.min(CHECK_INTERVAL), &mut task).await {
            return if quota.full() { Err(Outcome::OutOfDisk) } else { Ok(output) };
        }

        let worked = turn.elapsed();

        if lost.load(Ordering::Relaxed) {
            return Err(Outcome::Cancelled);
        }

        if started.elapsed() >= limit {
            return Err(Outcome::TimedOut);
        }

        if quota.exceeded() {
            return Err(Outcome::OutOfDisk);
        }

        let paused = Instant::now();

        if !signal.hold() {
            return Err(Outcome::Stopped);
        }

        limit = limit.saturating_add(paused.elapsed());
        signal.rest(worked);
    }
}

fn classify(error: &Error) -> Outcome {
    if let Some(exit) = error.downcast_ref::<I32Exit>() {
        return match exit.0 {
            0 => Outcome::Completed,
            code => Outcome::Exited(code),
        };
    }

    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => Outcome::OutOfFuel,
        _ => Outcome::Trapped(format!("{error:#}")),
    }
}
