use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use image::{ImageBuffer, Rgb};
use synapse_runtime::{Limits, Outcome, Runtime, TaskSpec};

const EMPTY: &str = r#"(module (memory (export "memory") 1) (func (export "_start")))"#;
const EMPTY_TASKS: usize = 1000;

struct Options {
    command: String,
    wasm: PathBuf,
    native: Option<PathBuf>,
    images: usize,
    batch: usize,
    width: u32,
    workers: Vec<usize>,
    repeat: usize,
    json: bool,
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1).collect()) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            eprintln!(
                "usage: synapse-bench <run|limits> <task.wasm> [--native PATH] [--images N] [--batch N] [--width PX] [--workers 1,2,4] \
                 [--repeat N] [--json]\n       synapse-bench runtime [--repeat N] [--json]"
            );

            return ExitCode::from(2);
        }
    };

    let root = std::env::temp_dir().join(format!("synapse-bench-{}", std::process::id()));

    let result = match options.command.as_str() {
        "run" => run(&options, &root),
        "limits" => limits(&options, &root),
        "runtime" => empty_tasks(&options, &root),
        other => Err(format!("unknown command {other}")),
    };

    let _ = fs::remove_dir_all(&root);

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(1)
        }
    }
}

fn parse(args: Vec<String>) -> Result<Options, String> {
    let mut iter = args.into_iter();
    let command = iter.next().ok_or("missing command")?;

    let wasm = match command.as_str() {
        "runtime" => PathBuf::new(),
        _ => PathBuf::from(iter.next().ok_or("missing task.wasm")?),
    };

    let mut options = Options {
        command,
        wasm,
        native: None,
        images: 64,
        batch: 4,
        width: 256,
        workers: vec![1, 2, 4, 8],
        repeat: 5,
        json: false,
    };

    while let Some(flag) = iter.next() {
        if flag == "--json" {
            options.json = true;

            continue;
        }

        let value = iter.next().ok_or(format!("missing value for {flag}"))?;

        match flag.as_str() {
            "--native" => options.native = Some(PathBuf::from(value)),
            "--images" => options.images = value.parse().map_err(|_| "bad --images")?,
            "--batch" => options.batch = value.parse().map_err(|_| "bad --batch")?,
            "--repeat" => options.repeat = value.parse().map_err(|_| "bad --repeat")?,
            "--width" => options.width = value.parse().map_err(|_| "bad --width")?,
            "--workers" => {
                options.workers = value
                    .split(',')
                    .map(|part| part.trim().parse::<usize>())
                    .collect::<Result<_, _>>()
                    .map_err(|_| "bad --workers")?;
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }

    if options.batch == 0 || options.images == 0 || options.repeat == 0 {
        return Err("--images, --batch and --repeat must be positive".into());
    }

    Ok(options)
}

fn generate(dir: &Path, count: usize) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;

    for index in 0..count {
        let mut state = 0x9E3779B97F4A7C15u64 ^ (index as u64 + 1).wrapping_mul(0xBF58476D1CE4E5B9);

        let image: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(1600, 1200, |x, y| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;

            let noise = (state & 0x1F) as u8;

            Rgb([
                ((x * 255 / 1600) as u8).wrapping_add(noise),
                ((y * 255 / 1200) as u8).wrapping_add(noise),
                (((x + y) * 255 / 2800) as u8).wrapping_add(noise),
            ])
        });

        image.save(dir.join(format!("img-{index:04}.png"))).map_err(|e| e.to_string())?;
    }

    Ok(())
}

fn batches(root: &Path, options: &Options) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let source = root.join("source");

    eprintln!("generating {} images (1600x1200)...", options.images);
    generate(&source, options.images)?;

    let mut files: Vec<PathBuf> =
        fs::read_dir(&source).map_err(|e| e.to_string())?.filter_map(|entry| entry.ok().map(|entry| entry.path())).collect();

    files.sort();

    let mut result = Vec::new();

    for (index, chunk) in files.chunks(options.batch).enumerate() {
        let input = root.join("in").join(index.to_string());
        let output = root.join("out").join(index.to_string());

        fs::create_dir_all(&input).map_err(|e| e.to_string())?;
        fs::create_dir_all(&output).map_err(|e| e.to_string())?;

        for file in chunk {
            fs::copy(file, input.join(file.file_name().ok_or("file name")?)).map_err(|e| e.to_string())?;
        }

        result.push((input, output));
    }

    Ok(result)
}

fn spec(input: &Path, output: &Path, width: u32, limits: Limits) -> TaskSpec {
    TaskSpec {
        args: vec!["image-resize".into(), "/in".into(), "/out".into(), width.to_string()],
        input_dir: input.to_path_buf(),
        output_dir: output.to_path_buf(),
        limits,
        signal: Default::default(),
        lost: Default::default(),
    }
}

fn run(options: &Options, root: &Path) -> Result<(), String> {
    let tasks = batches(root, options)?;
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let bytes = fs::read(&options.wasm).map_err(|e| e.to_string())?;
    let module = runtime.compile(&bytes).map_err(|e| e.to_string())?;

    eprintln!("{} tasks of {} images each, resize to {}px\n", tasks.len(), options.batch, options.width);
    header(options);

    let mut base_wasm: Option<Duration> = None;
    let mut base_native: Option<Duration> = None;

    for &workers in &options.workers {
        let times = repeated(options.repeat, || {
            timed(&tasks, workers, |input, output| {
                let task = spec(input, output, options.width, Limits::default());
                let report = runtime.run(&module, &task).map_err(|e| e.to_string())?;

                match report.outcome {
                    Outcome::Completed => Ok(()),
                    other => Err(format!("task failed: {other:?}")),
                }
            })
        })?;

        let base = *base_wasm.get_or_insert(times.median);
        print_row(options, "wasm", workers, &times, options.images, base);
    }

    if let Some(native) = &options.native {
        for &workers in &options.workers {
            let times = repeated(options.repeat, || {
                timed(&tasks, workers, |input, output| {
                    let status = Command::new(native)
                        .arg(input)
                        .arg(output)
                        .arg(options.width.to_string())
                        .stdout(Stdio::null())
                        .status()
                        .map_err(|e| e.to_string())?;

                    if status.success() {
                        Ok(())
                    } else {
                        Err(format!("native exited {status}"))
                    }
                })
            })?;

            let base = *base_native.get_or_insert(times.median);
            print_row(options, "native", workers, &times, options.images, base);
        }
    }

    Ok(())
}

/// The times of the runs of one case.
#[derive(Debug, PartialEq)]
struct Times {
    median: Duration,
    fastest: Duration,
    slowest: Duration,
    runs: usize,
}

impl Times {
    fn of(mut runs: Vec<Duration>) -> Option<Self> {
        runs.sort();

        Some(Self {
            median: *runs.get(runs.len() / 2)?,
            fastest: *runs.first()?,
            slowest: *runs.last()?,
            runs: runs.len(),
        })
    }
}

/// Runs a case once to warm up, then as often as asked.
fn repeated(runs: usize, mut case: impl FnMut() -> Result<Duration, String>) -> Result<Times, String> {
    case()?;

    let times = (0..runs).map(|_| case()).collect::<Result<Vec<_>, _>>()?;

    Times::of(times).ok_or_else(|| "nothing ran".into())
}

fn header(options: &Options) {
    if options.json {
        return;
    }

    println!(
        "{:<16} {:>8} {:>10} {:>10} {:>10} {:>10} {:>9}",
        "case", "workers", "median ms", "fastest", "slowest", "items/s", "speedup"
    );
}

fn print_row(options: &Options, case: &str, workers: usize, times: &Times, items: usize, base: Duration) {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let (median, fastest, slowest) = (ms(times.median), ms(times.fastest), ms(times.slowest));
    let rate = items as f64 / times.median.as_secs_f64();
    let speedup = base.as_secs_f64() / times.median.as_secs_f64();

    if options.json {
        println!(
            "{{\"case\":\"{case}\",\"workers\":{workers},\"runs\":{},\"median_ms\":{median:.3},\"fastest_ms\":{fastest:.3},\
             \"slowest_ms\":{slowest:.3},\"items_per_second\":{rate:.3},\"speedup\":{speedup:.3}}}",
            times.runs
        );

        return;
    }

    println!("{case:<16} {workers:>8} {median:>10.2} {fastest:>10.2} {slowest:>10.2} {rate:>10.1} {speedup:>8.2}x");
}

/// What the runtime costs besides the work of a task.
fn empty_tasks(options: &Options, root: &Path) -> Result<(), String> {
    let (input, output) = (root.join("in"), root.join("out"));

    fs::create_dir_all(&input).map_err(|e| e.to_string())?;
    fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    header(options);

    let start = || {
        let started = Instant::now();
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        let elapsed = started.elapsed();

        drop(runtime);

        Ok(elapsed)
    };
    let times = repeated(options.repeat, start)?;

    print_row(options, "start", 1, &times, 1, times.median);

    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let compile = || {
        let started = Instant::now();

        runtime.compile(EMPTY.as_bytes()).map(|_| started.elapsed()).map_err(|e| e.to_string())
    };
    let times = repeated(options.repeat, compile)?;

    print_row(options, "compile", 1, &times, 1, times.median);

    let module = runtime.compile(EMPTY.as_bytes()).map_err(|e| e.to_string())?;
    let task = spec(&input, &output, 0, Limits::default());
    let run = || {
        let started = Instant::now();

        for _ in 0..EMPTY_TASKS {
            let report = runtime.run(&module, &task).map_err(|e| e.to_string())?;

            if report.outcome != Outcome::Completed {
                return Err(format!("task failed: {:?}", report.outcome));
            }
        }

        Ok(started.elapsed())
    };
    let times = repeated(options.repeat, run)?;

    print_row(options, "1000 empty tasks", 1, &times, EMPTY_TASKS, times.median);

    Ok(())
}

fn timed<F>(tasks: &[(PathBuf, PathBuf)], workers: usize, job: F) -> Result<Duration, String>
where
    F: Fn(&Path, &Path) -> Result<(), String> + Sync,
{
    for (_, output) in tasks {
        let _ = fs::remove_dir_all(output);
        fs::create_dir_all(output).map_err(|e| e.to_string())?;
    }

    let next = AtomicUsize::new(0);
    let started = Instant::now();

    let failures: Vec<String> = thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut errors = Vec::new();

                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);

                        let Some((input, output)) = tasks.get(index) else {
                            break;
                        };

                        if let Err(error) = job(input, output) {
                            errors.push(error);
                        }
                    }

                    errors
                })
            })
            .collect();

        handles.into_iter().flat_map(|handle| handle.join().unwrap_or_default()).collect()
    });

    if let Some(first) = failures.first() {
        return Err(first.clone());
    }

    Ok(started.elapsed())
}

fn limits(options: &Options, root: &Path) -> Result<(), String> {
    let small = Options {
        command: String::new(),
        wasm: options.wasm.clone(),
        native: None,
        images: 2,
        batch: 2,
        width: options.width,
        workers: vec![1],
        repeat: 1,
        json: false,
    };

    let tasks = batches(root, &small)?;
    let (input, output) = tasks.first().ok_or("no batch")?;

    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let bytes = fs::read(&options.wasm).map_err(|e| e.to_string())?;
    let module = runtime.compile(&bytes).map_err(|e| e.to_string())?;

    let scenarios: Vec<(&str, Limits)> = vec![
        ("default limits", Limits::default()),
        (
            "fuel 1M",
            Limits {
                fuel: 1_000_000,
                ..Limits::default()
            },
        ),
        (
            "timeout 100ms",
            Limits {
                timeout: Duration::from_millis(100),
                ..Limits::default()
            },
        ),
        (
            "memory 8MB",
            Limits {
                memory_bytes: 8 * 1024 * 1024,
                ..Limits::default()
            },
        ),
    ];

    println!("{:<16} {:>10} {:>14}  outcome", "scenario", "wall", "fuel used");

    for (name, limits) in scenarios {
        let task = spec(input, output, options.width, limits);
        let report = runtime.run(&module, &task).map_err(|e| e.to_string())?;

        println!("{:<16} {:>9.0}ms {:>14}  {:?}", name, report.elapsed.as_secs_f64() * 1000.0, report.fuel_used, report.outcome);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_run_only_warms_up() {
        let mut left = vec![2, 9, 4, 100].into_iter().map(Duration::from_secs).rev();
        let times = repeated(3, || left.next().ok_or("too many runs".into())).unwrap();

        assert_eq!(
            times,
            Times {
                median: Duration::from_secs(4),
                fastest: Duration::from_secs(2),
                slowest: Duration::from_secs(9),
                runs: 3,
            }
        );
        assert_eq!(repeated(1, || Err("broken".into())), Err("broken".into()));
    }
}
