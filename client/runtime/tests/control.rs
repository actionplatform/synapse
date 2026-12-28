use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_runtime::{Limits, Outcome, Runtime, Signal, TaskSpec};

const ENDLESS: &[u8] = br#"(module (memory (export "memory") 1) (func (export "_start") (loop br 0)))"#;

const SHORT: &[u8] = br#"(module (memory (export "memory") 1) (func (export "_start")))"#;

const SLEEPING: &[u8] = br#"(module
    (import "wasi_snapshot_preview1" "poll_oneoff" (func $poll (param i32 i32 i32 i32) (result i32)))
    (memory (export "memory") 1)
    (func (export "_start")
        (i32.store (i32.const 16) (i32.const 1))
        (i64.store (i32.const 24) (i64.const 8000000000))
        (drop (call $poll (i32.const 0) (i32.const 64) (i32.const 1) (i32.const 128)))))"#;

fn run(name: &str, timeout: Duration, signal: Arc<Signal>) -> Outcome {
    execute(ENDLESS, name, timeout, signal)
}

fn execute(wasm: &[u8], name: &str, timeout: Duration, signal: Arc<Signal>) -> Outcome {
    supervise(wasm, name, timeout, signal, Arc::default())
}

fn supervise(wasm: &[u8], name: &str, timeout: Duration, signal: Arc<Signal>, lost: Arc<AtomicBool>) -> Outcome {
    let dir = std::env::temp_dir().join(format!("synapse-control-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let runtime = Runtime::new().unwrap();
    let module = runtime.compile(wasm).unwrap();

    let spec = TaskSpec {
        args: Vec::new(),
        input_dir: dir.clone(),
        output_dir: dir.clone(),
        limits: Limits {
            timeout,
            ..Limits::default()
        },
        signal,
        lost,
    };

    let report = runtime.run(&module, &spec).unwrap();
    std::fs::remove_dir_all(dir).unwrap();

    report.outcome
}

#[test]
fn a_task_ends_when_it_keeps_too_much() {
    let dir = std::env::temp_dir().join(format!("synapse-control-{}-disk", std::process::id()));
    let output = dir.join("out");

    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("large"), [0; 100]).unwrap();

    let runtime = Runtime::new().unwrap();
    let run = |wasm, output_bytes, timeout| {
        let module = runtime.compile(wasm).unwrap();

        let spec = TaskSpec {
            args: Vec::new(),
            input_dir: dir.clone(),
            output_dir: output.clone(),
            limits: Limits {
                output_bytes,
                timeout,
                ..Limits::default()
            },
            signal: Arc::default(),
            lost: Arc::default(),
        };

        runtime.run(&module, &spec).unwrap().outcome
    };

    assert_eq!(run(ENDLESS, 99, Duration::from_secs(60)), Outcome::OutOfDisk);
    assert_eq!(run(ENDLESS, 100, Duration::from_millis(500)), Outcome::TimedOut);
    assert_eq!(run(SHORT, 99, Duration::from_secs(60)), Outcome::OutOfDisk);
    assert_eq!(run(SHORT, 100, Duration::from_secs(60)), Outcome::Completed);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_task_ends_at_its_time_limit() {
    let started = Instant::now();

    assert_eq!(run("limit", Duration::from_millis(300), Arc::default()), Outcome::TimedOut);
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[test]
fn a_sleeping_task_ends_at_its_time_limit() {
    let started = Instant::now();

    assert_eq!(execute(SLEEPING, "sleep", Duration::from_secs(1), Arc::default()), Outcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_sleeping_task_stops_when_the_agent_does() {
    let signal = Arc::new(Signal::default());

    let stopping = thread::spawn({
        let signal = signal.clone();

        move || {
            thread::sleep(Duration::from_millis(300));
            signal.stop();
        }
    });

    let started = Instant::now();

    assert_eq!(execute(SLEEPING, "sleep-stop", Duration::from_secs(60), signal), Outcome::Stopped);
    assert!(started.elapsed() < Duration::from_secs(4));
    stopping.join().unwrap();
}

#[test]
fn a_running_task_stops_when_the_agent_does() {
    let signal = Arc::new(Signal::default());

    let stopping = thread::spawn({
        let signal = signal.clone();

        move || {
            thread::sleep(Duration::from_millis(300));
            signal.stop();
        }
    });

    assert_eq!(run("stop", Duration::from_secs(60), signal), Outcome::Stopped);
    stopping.join().unwrap();
}

#[test]
fn a_task_the_server_took_back_ends() {
    let lost = Arc::new(AtomicBool::new(false));

    let losing = thread::spawn({
        let lost = lost.clone();

        move || {
            thread::sleep(Duration::from_millis(300));
            lost.store(true, Ordering::Relaxed);
        }
    });

    assert_eq!(supervise(ENDLESS, "lost", Duration::from_secs(60), Arc::default(), lost), Outcome::Cancelled);
    losing.join().unwrap();
}

#[test]
fn a_pause_does_not_count_as_running_time() {
    let signal = Arc::new(Signal::default());
    signal.set_paused(true);

    let resuming = thread::spawn({
        let signal = signal.clone();

        move || {
            thread::sleep(Duration::from_millis(700));
            signal.set_paused(false);
        }
    });

    let started = Instant::now();

    assert_eq!(run("pause", Duration::from_millis(400), signal), Outcome::TimedOut);
    assert!(started.elapsed() >= Duration::from_millis(900));
    resuming.join().unwrap();
}

#[test]
fn a_runtime_runs_one_task_after_another() {
    let dir = std::env::temp_dir().join(format!("synapse-control-{}-again", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let runtime = Runtime::new().unwrap();
    let module = runtime.compile(br#"(module (memory (export "memory") 1) (func (export "_start")))"#).unwrap();
    let spec = TaskSpec {
        args: Vec::new(),
        input_dir: dir.clone(),
        output_dir: dir.clone(),
        limits: Limits::default(),
        signal: Arc::default(),
        lost: Arc::default(),
    };

    for _ in 0..3 {
        assert_eq!(runtime.run(&module, &spec).unwrap().outcome, Outcome::Completed);
    }

    std::fs::remove_dir_all(dir).unwrap();
}
