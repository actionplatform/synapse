# Python SDK

The package in `sdk/python` sends tasks to a cluster through the [HTTP API](protocol-api.md) and returns futures. It needs Python 3.9 or newer and has no dependencies.

```bash
pip install ./sdk/python
```

It is not published to a package index.

## Connect

```python
from synapse import Cluster

cluster = Cluster(url="http://127.0.0.1:7878", token="syn_admin_...")
```

Without arguments, `SYNAPSE_SERVER` and `SYNAPSE_TOKEN` are used. The SDK needs the admin token, not the join token. Use an HTTPS address outside a trusted network, see [Security](security.md).

## WebAssembly tasks

`submit` sends one task and `map` sends one task per element. The module is a path or bytes, see [Writing tasks](writing-tasks.md).

```python
future = cluster.submit("image-resize.wasm", ["a.png", "b.png"], args=["/in", "/out", "256"])
result = future.result(timeout=60)

for name, content in result.outputs.items():
    print(name, len(content))
```

An input is a path, a `(name, bytes)` pair, a dict of names to bytes or paths, or a list of these. Each element of `map` is the input of one task, so a list inside it makes a batch.

`args` are the arguments after the program name, `["/in", "/out"]` by default.

## Shell and Docker tasks

They run on any `synapse agent`, not on browser or Android nodes. The log is the only output.

```python
print(cluster.run("uname -a").result(timeout=60).log)

job = cluster.map_run("make test SHARD=$SHARD", [{"SHARD": 1}, {"SHARD": 2}], image="alpine")
job.gather(timeout=600)
```

## Options

| Option | Default | Meaning |
|---|---|---|
| `memory` | `"512MB"`, none for commands | A number of MB or text such as `"256MB"` or `"2g"` |
| `cpu` | `1` | A task runs on one core. A larger value is refused |
| `disk` | none | Free disk the node must have when a command starts, written as `memory`. Only `run` and `map_run` take it |
| `timeout` | `300`, `3600` for commands | Seconds of one attempt |
| `runs_on` | `()` | Labels the node must have |
| `requires` | `()` | Tools the node must have, such as `("go",)`. See [Tools](workflows.md#tools) |
| `retries` | `0` | Times the SDK sends the task again |
| `retry_exceptions` | `False` | Also retry errors of the task itself |
| `pure` | `True`, `False` for commands | Equal tasks run once |
| `check` | `True` | Refuse at once what no node can serve |
| `validate` | `False` | Only for `submit` and `map`. [Compare the results](scheduling-and-reliability.md#validating-results) of different nodes. `result.validated` says if two were equal |

## What enforces the resources

| Resource | WebAssembly | Docker command | Plain command |
|---|---|---|---|
| Memory | Reserved on the node and enforced by the runtime | Reserved on the node and enforced by Docker | Only reserved on the node |
| CPU | One thread, limited by fuel | Not limited | Not limited |
| Time | Enforced | Enforced | Enforced |

## Futures

| Call | Result |
|---|---|
| `future.result(timeout)` | A `Result` with `outputs`, `log`, `outcome`, `agent`, `elapsed_ms`, `attempts` and `validated`. Raises `TaskFailed` |
| `future.exception(timeout)` | The error, or `None` |
| `future.status()`, `future.done()` | State read from the server |
| `job.as_completed(timeout)` | Each future as its task ends |
| `job.gather(timeout, return_exceptions=False)` | Results in the order of the inputs |

A wait reads only the tasks that ended since the last read, and a result is downloaded just before its future is yielded.

A wait that runs out raises `ResultTimeout` and leaves the task running. Retries happen while the program reads the state of a future, so a program that exits does not retry.

## Deterministic keys

The key of a pure task is a SHA-256 of the module or command, the arguments, the input names and contents, the image, the environment, the labels and the resources.

- Inside one `Cluster` object, equal tasks share one future, in `submit`, `map`, `run` and `map_run`.
- `submit` and `run` also name the job after the key, so another program that sends the same task gets the one already on the server, while the server keeps it.
- `map` and `map_run` keep all their tasks in one job and do not look for earlier ones.

Each pure `submit` takes one job of the cluster, and a server allows 100 jobs by default. Use `map` for many tasks. Pass `pure=False` for tasks with side effects or random results.

An image tag can point to new content without changing the key.

## Retries

`retries` covers a task whose node crashed or stopped answering, a lost task, a revoked node and a failed transfer. Errors of the task need `retry_exceptions=True`.

The server also retries on its own: a WebAssembly task runs up to three attempts for any failure, with a growing wait between them, before the SDK sees it as failed. A command that fails is not repeated. The work of a crashed or revoked node goes to another one, so a command [may run again](scheduling-and-reliability.md#lost-nodes). The work of a crashed node is given up after about 60 seconds.

## Repeats and memory

Each task carries a request key, so a creation that lost its answer is sent again and runs once. A module is uploaded once by a `Cluster` object, and again when the server dropped it. The object remembers up to 1,024 pure tasks and 256 MB of their outputs. A task with `retries=0` does not keep its inputs.

## Failing at submission

Before sending, the SDK asks for the nodes and raises `Unschedulable` when none has the memory, the cores, the labels, the tools and the shell permission the task needs, or when a file is larger than the server accepts. Pass `check=False` to queue work for nodes that will join later.

The server repeats the check for memory, labels, tools and the shell permission, see [Placement](scheduling-and-reliability.md#placement). With `check=False` the task carries `wait_for_node` and the server queues it.

## Limits of this version

- Python functions cannot be sent as tasks, only WebAssembly modules and commands.
- State is read by polling.
- A `Cluster` object is not safe to share between threads.
