use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use wasmtime::{Error, Result};
pub use wasmtime::Module;
use wasmtime::{Config, Engine, Linker, Store, StoreLimits, StoreLimitsBuilder, Trap};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::{FsPerms, I32Exit, WasiCtxBuilder};

const EPOCH_TICK: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub struct Limits {
    pub memory_bytes: usize,
    pub fuel: u64,
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 512 * 1024 * 1024,
            fuel: u64::MAX / 2,
            timeout: Duration::from_secs(300),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskSpec {
    pub args: Vec<String>,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
    pub limits: Limits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Exited(i32),
    OutOfFuel,
    TimedOut,
    Trapped(String),
}

#[derive(Debug, Clone)]
pub struct Report {
    pub outcome: Outcome,
    pub fuel_used: u64,
    pub elapsed: Duration,
}

struct State {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

pub struct Runtime {
    engine: Engine,
    stop: Arc<AtomicBool>,
    ticker: Option<JoinHandle<()>>,
}

impl Runtime {
    pub fn new() -> Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.epoch_interruption(true);
        config.relaxed_simd_deterministic(true);

        let engine = Engine::new(&config)?;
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
            stop,
            ticker: Some(ticker),
        })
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

        let ticks = (spec.limits.timeout.as_millis() / EPOCH_TICK.as_millis()).max(1) as u64;
        store.set_epoch_deadline(ticks);

        let mut linker: Linker<State> = Linker::new(&self.engine);
        p1::add_to_linker_sync(&mut linker, |state: &mut State| &mut state.wasi)?;

        let started = Instant::now();
        let instance = linker.instantiate(&mut store, module)?;
        let start = instance.get_typed_func::<(), ()>(&mut store, "_start")?;
        let result = start.call(&mut store, ());

        let elapsed = started.elapsed();
        let fuel_used = spec.limits.fuel.saturating_sub(store.get_fuel().unwrap_or(0));

        let outcome = match result {
            Ok(()) => Outcome::Completed,
            Err(error) => classify(&error),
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

fn classify(error: &Error) -> Outcome {
    if let Some(exit) = error.downcast_ref::<I32Exit>() {
        return match exit.0 {
            0 => Outcome::Completed,
            code => Outcome::Exited(code),
        };
    }

    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => Outcome::OutOfFuel,
        Some(Trap::Interrupt) => Outcome::TimedOut,
        _ => Outcome::Trapped(format!("{error:#}")),
    }
}
