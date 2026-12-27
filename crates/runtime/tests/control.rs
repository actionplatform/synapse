use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_runtime::{Limits, Outcome, Runtime, Signal, TaskSpec};

const ENDLESS: &[u8] = br#"(module (memory (export "memory") 1) (func (export "_start") (loop br 0)))"#;

fn run(name: &str, timeout: Duration, signal: Arc<Signal>) -> Outcome {
    let dir = std::env::temp_dir().join(format!("synapse-control-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let runtime = Runtime::new().unwrap();
    let module = runtime.compile(ENDLESS).unwrap();

    let spec = TaskSpec {
        args: Vec::new(),
        input_dir: dir.clone(),
        output_dir: dir.clone(),
        limits: Limits {
            timeout,
            ..Limits::default()
        },
        signal,
    };

    let report = runtime.run(&module, &spec).unwrap();
    std::fs::remove_dir_all(dir).unwrap();

    report.outcome
}

#[test]
fn a_task_ends_at_its_time_limit() {
    let started = Instant::now();

    assert_eq!(run("limit", Duration::from_millis(300), Arc::default()), Outcome::TimedOut);
    assert!(started.elapsed() >= Duration::from_millis(300));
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
