use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use image::{ImageBuffer, Rgb};
use synapse_runtime::{Limits, Outcome, Runtime, TaskSpec};

struct Options {
    command: String,
    wasm: PathBuf,
    native: Option<PathBuf>,
    images: usize,
    batch: usize,
    width: u32,
    workers: Vec<usize>,
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1).collect()) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            eprintln!(
                "usage: synapse-bench <run|limits> <task.wasm> [--native PATH] [--images N] [--batch N] [--width PX] [--workers 1,2,4]"
            );

            return ExitCode::from(2);
        }
    };

    let root = std::env::temp_dir().join(format!("synapse-bench-{}", std::process::id()));

    let result = match options.command.as_str() {
        "run" => run(&options, &root),
        "limits" => limits(&options, &root),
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
    let wasm = PathBuf::from(iter.next().ok_or("missing task.wasm")?);

    let mut options = Options {
        command,
        wasm,
        native: None,
        images: 64,
        batch: 4,
        width: 256,
        workers: vec![1, 2, 4, 8],
    };

    while let Some(flag) = iter.next() {
        let value = iter.next().ok_or(format!("missing value for {flag}"))?;

        match flag.as_str() {
            "--native" => options.native = Some(PathBuf::from(value)),
            "--images" => options.images = value.parse().map_err(|_| "bad --images")?,
            "--batch" => options.batch = value.parse().map_err(|_| "bad --batch")?,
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

    if options.batch == 0 || options.images == 0 {
        return Err("--images and --batch must be positive".into());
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

        image
            .save(dir.join(format!("img-{index:04}.png")))
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

fn batches(root: &Path, options: &Options) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let source = root.join("source");

    println!("generating {} images (1600x1200)...", options.images);
    generate(&source, options.images)?;

    let mut files: Vec<PathBuf> = fs::read_dir(&source)
        .map_err(|e| e.to_string())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();

    files.sort();

    let mut result = Vec::new();

    for (index, chunk) in files.chunks(options.batch).enumerate() {
        let input = root.join("in").join(index.to_string());
        let output = root.join("out").join(index.to_string());

        fs::create_dir_all(&input).map_err(|e| e.to_string())?;
        fs::create_dir_all(&output).map_err(|e| e.to_string())?;

        for file in chunk {
            fs::copy(file, input.join(file.file_name().ok_or("file name")?))
                .map_err(|e| e.to_string())?;
        }

        result.push((input, output));
    }

    Ok(result)
}

fn spec(input: &Path, output: &Path, width: u32, limits: Limits) -> TaskSpec {
    TaskSpec {
        args: vec![
            "image-resize".into(),
            "/in".into(),
            "/out".into(),
            width.to_string(),
        ],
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

    println!(
        "{} tasks of {} images each, resize to {}px\n",
        tasks.len(),
        options.batch,
        options.width
    );
    println!(
        "{:<8} {:>8} {:>12} {:>10} {:>10}",
        "mode", "workers", "wall", "img/s", "speedup"
    );

    let mut base_wasm: Option<Duration> = None;
    let mut base_native: Option<Duration> = None;

    for &workers in &options.workers {
        let elapsed = timed(&tasks, workers, |input, output| {
            let task = spec(input, output, options.width, Limits::default());
            let report = runtime.run(&module, &task).map_err(|e| e.to_string())?;

            match report.outcome {
                Outcome::Completed => Ok(()),
                other => Err(format!("task failed: {other:?}")),
            }
        })?;

        let base = *base_wasm.get_or_insert(elapsed);
        print_row("wasm", workers, elapsed, options.images, base);
    }

    if let Some(native) = &options.native {
        for &workers in &options.workers {
            let elapsed = timed(&tasks, workers, |input, output| {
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
            })?;

            let base = *base_native.get_or_insert(elapsed);
            print_row("native", workers, elapsed, options.images, base);
        }
    }

    Ok(())
}

fn print_row(mode: &str, workers: usize, elapsed: Duration, images: usize, base: Duration) {
    println!(
        "{:<8} {:>8} {:>11.2}s {:>10.1} {:>9.2}x",
        mode,
        workers,
        elapsed.as_secs_f64(),
        images as f64 / elapsed.as_secs_f64(),
        base.as_secs_f64() / elapsed.as_secs_f64()
    );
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

        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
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

    println!(
        "{:<16} {:>10} {:>14}  outcome",
        "scenario", "wall", "fuel used"
    );

    for (name, limits) in scenarios {
        let task = spec(input, output, options.width, limits);
        let report = runtime.run(&module, &task).map_err(|e| e.to_string())?;

        println!(
            "{:<16} {:>9.0}ms {:>14}  {:?}",
            name,
            report.elapsed.as_secs_f64() * 1000.0,
            report.fuel_used,
            report.outcome
        );
    }

    Ok(())
}
