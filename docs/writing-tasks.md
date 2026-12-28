# Writing tasks

A Synapse task is a WebAssembly module that reads files from `/in` and writes files to `/out`. This guide describes the contract and shows how to build one.

## The contract

| Aspect | Rule |
|---|---|
| Format | Core WebAssembly module, WASI preview 1 (`wasm32-wasip1`) |
| Entry point | `_start`, which a normal `main` provides |
| Arguments | The task's `args` list becomes the process arguments. `argv[0]` is the first element |
| Input | Read only files under `/in`. Their names are the task's `input_names` |
| Output | Write files under `/out`. Every file in `/out` is uploaded when the task succeeds |
| Success | Return normally or exit with code 0 |
| Failure | Exit with a non-zero code, panic or trap. The task is retried after a wait, up to 3 attempts, and then goes to [quarantine](scheduling-and-reliability.md#quarantine) |
| Network | None |
| Other filesystem | None |
| Threads | One core per task. Do not rely on threads |
| Memory | Up to `memory_mb` (default 512 MB), reserved on the node while the task runs |
| Time | Up to `timeout_secs` (default 300 s) |

A [browser](browser-worker.md#limits-of-a-task) may also run the task. It gives a task no more memory than its owner shares, 512 MB by default, and it does not count fuel. The [Android agent](android.md) shares 512 MB by default too. Keep tasks small if browsers or phones are part of the cluster.

Design tasks to be **idempotent and deterministic**: the same inputs should always produce the same output files. Synapse may run a task more than once and keeps only the first successful result.

### Deterministic results

`synapse submit --validate` compares the output files of different machines byte by byte, so an honest node looks wrong if the module does not always write the same bytes. Avoid in the output:

- The time, and random numbers without a fixed seed.
- The order of a hash map. In Rust, the order of `HashMap` changes on each run: sort, or use `BTreeMap`.
- The bits of a NaN, which depend on the processor. Other floating point results are the same everywhere.
- Relaxed SIMD instructions, if a [browser](browser-worker.md) may run the task. The other agents always run them in their deterministic form.

Run a job once without `--validate` on two machines and compare the files if you are not sure.

## Example in Rust

The bundled example is `examples/image-resize`. It takes an input directory, an output directory and a width:

```rust
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use image::imageops::FilterType;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();

    if args.len() != 4 {
        eprintln!("usage: image-resize <in_dir> <out_dir> <width>");
        return ExitCode::from(2);
    }

    let width: u32 = match args[3].parse() {
        Ok(value) => value,
        Err(_) => return ExitCode::from(2),
    };

    match run(Path::new(&args[1]), Path::new(&args[2]), width) {
        Ok(count) => {
            println!("resized {count}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}
```

When submitted with `--args "image-resize /in /out 256"`, the module sees `/in` and `/out` as its directories.

The same source also compiles natively, which is useful for testing and for benchmarking the cost of the sandbox.

## Building

```bash
rustup target add wasm32-wasip1
cargo build --release --target wasm32-wasip1
```

Recommended release settings in `Cargo.toml`:

```toml
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

The result is `target/wasm32-wasip1/release/<name>.wasm`.

Keep the task crate outside the main workspace, or add an empty `[workspace]` table to its `Cargo.toml`, so Cargo does not try to build it for the host.

## Running your own task

```bash
synapse submit --module my-task.wasm --input ./data --out ./results \
  --batch 10 --args "my-task /in /out"
```

`submit` sends every file directly inside `--input`, except hidden ones.

## Other languages

Anything that compiles to `wasm32-wasip1` works.

| Language | Notes |
|---|---|
| Rust | Best supported |
| C and C++ | Use the WASI SDK |
| Go | `GOOS=wasip1 GOARCH=wasm`. Binaries are large and run on one thread. TinyGo produces smaller output |
| Python | Possible for simple scripts through a WASI build of CPython. Native packages such as NumPy and Pillow are not available |
| Other | Zig, AssemblyScript and others that target WASI |

Libraries that rely on native code are the main obstacle. Tesseract (OCR), FFmpeg and OpenCV, for example, have no official WASI builds. A native execution backend for such work is planned.

## Testing a task locally

Run it without any server using the benchmark harness:

```bash
synapse-bench limits my-task.wasm
synapse-bench run my-task.wasm --images 16 --workers 1,2,4
```

`limits` shows how the task behaves under tight fuel, time and memory limits. `run` is built around image inputs, so for other kinds of tasks submit through a local server instead.

## Debugging

- Standard output and standard error from the module are currently discarded by the runtime. Report problems through the exit code and, for now, by writing a log file to `/out`.
- A failed task keeps its outcome message. See it in `GET /v1/jobs/{id}` (`outcome`), or in the server log.
- `OutOfFuel`, `TimedOut` and `Trapped` mean a limit was hit. Raise `--memory-mb` or `--timeout-secs`, or reduce the batch size.
- `OutOfDisk` means that the task wrote too much to `/out`. Reduce the batch size, or run it on an agent with more free disk.
