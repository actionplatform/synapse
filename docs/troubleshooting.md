# Troubleshooting

## Agent cannot connect

Symptom: the agent prints `register failed: ... retrying in Ns`.

- Check the server is running and listening on the address you gave. Start it with `--bind 0.0.0.0:7878` to accept other machines. `127.0.0.1` accepts only local connections.
- Check you used the server machine's real address, not `localhost`, on the other machines.
- Check the firewall allows TCP `7878` on the server machine. See [Deployment](deployment.md#network-requirements).
- Test from the agent machine: `curl http://SERVER:7878/` should return JSON that names `synapse-server` and its version.

## `server answered 401 Unauthorized`

`this server has no cluster with this token` means that the cluster was never created on this server, or that the server lost its state. Create it with `synapse token --email EMAIL`, and add `--token ADMIN_TOKEN` to keep the token you have. `the session ended` means that 7 days passed or the password changed: sign in again.

`this node was revoked` means that the owner of the cluster shut this machine out. The agent stops its tasks and ends. To join again as a new node, press **Leave the cluster** in the desktop app and join again, or delete the key file of the agent, `~/.synapse/node.key` by default.

Otherwise the token is missing, too weak or of the wrong kind. Clients use the admin token (`syn_admin_...`) and agents use the join token (`syn_join_...`). For an agent, it can also mean that:

- its key is not known to this cluster;
- its clock is wrong by more than five minutes;
- it is newer than 0.6.0 and the server is not: [upgrade the server first](deployment.md#upgrading);
- it is 0.6.0 or older and the date is after 26 January 2027: update it;
- a proxy changes the `Host` header: see [Behind a proxy](deployment.md#behind-a-proxy).

## The cluster is empty

Every admin token opens its own cluster. Compare the join token on both sides with `synapse join-token`.

## `server answered 413`, `429` or `507`

A [limit](deployment.md#limits) was reached: `413` is the size of one request, `429` the number of nodes, jobs or tasks, `507` the storage. The message says which one. Finished jobs make room 10 minutes after they end.

## Agent registered but takes no work

- Run `synapse nodes`. The agent should be `online`.
- Confirm a job exists: tasks only become available after `POST /ready`, which `submit` does after uploading all inputs.
- If you restarted the server, agents re-register on their next poll. Wait a few seconds.

## The Android app does not work

- `Paused: ...`, or `paused` in `synapse nodes`: a rule is broken, and the text in the app says which one. By default the phone must be charging and on Wi-Fi.
- `Joining the cluster. register failed: ...`: the message has the reason. The phone must reach the address of the server, and `localhost` is the phone itself.
- `App not installed` when updating: the new APK has another signature. Uninstall the old one first.
- The node disappears after 15 to 30 seconds: the phone is paused and the server is of a version that does not show pauses. Update the server, or change the rule in the app.
- It stops after some hours: exclude the app from battery optimization. Some brands have one more setting of their own.

## A browser does not join

- `The server refused this browser`: the join token is from another cluster, the clock of the device is wrong by more than five minutes, or its key was revoked.
- The state shows `paused, page hidden`: the page takes tasks only while it is visible.
- `runtime error: the module needs more memory than the task allows`: raise the memory limit of the task.
- Behind a proxy, `/join`, `/worker/` and `/v1/` must all reach the server.

## Tasks stay `pending`

No agent is claiming them. Check agents are online and not all busy. Increase `--concurrency` or add machines.

Each task reserves its memory limit, so a node with 4 GB runs at most eight tasks of 512 MB. Lower `--memory-mb` of the job, or raise it on the agent if it was set.

## `no node of this cluster ...`

The task was refused with `422` because no node could ever run it. The message says what is missing:

- `the tool ... is missing`: [install it](cli-reference.md#synapse-install-key-tool) on a node, or change `requires`.
- `has the memory this task asks for`: lower the memory limit of the task or add a larger machine.
- `the label ... is missing`: add the label to a node with `--label`, or change `runs_on`.
- `the task avoids the label ...`: every node has a label the task avoids.
- `the task does not tolerate the taint ...`: add the taint to `tolerates`.
- `shell commands are refused`: browser nodes run only WebAssembly, and so does the Android app without Synapse Linux, and agents from older versions refuse commands until upgraded.

## Tasks stay `running` then return to `pending`

The node was lost: the agent was stopped, lost the network or hung for more than 60 seconds without heartbeats. The task goes to another node after a short wait, and a command may [run again](scheduling-and-reliability.md#lost-nodes).

## A task is `quarantined`

It used all its attempts or lost 3 nodes. Read its outcome in `GET /v1/jobs/{id}`, fix the cause, such as a node without enough memory, and run `synapse release <task id>`. If the module itself is wrong, submit a new job.

## `no two nodes of this cluster can run this task`

`--validate` needs two agents with different keys, and enough memory and the right labels on both. Agents of the same machine are one node: see below.

## `another agent of this device joined the cluster`

One device is one node, so the last agent to join takes the place of the one before, which stops. This happens with the desktop app and `synapse agent` on the same machine, and with virtual machines copied with the same machine id. Give copied machines a new machine id, or start each agent with its own `--device` name and `--key-file`. An agent in a container has no machine id and counts by its key.

## A validated task goes to quarantine

- `three nodes returned three different results`: the module does not write the same bytes each time. See [Writing tasks](writing-tasks.md#deterministic-results).
- `two nodes returned different results and no third node can decide`: add a node and run `synapse release <task id>`.

A node with a number in the `WRONG` column of `synapse nodes` returned something the other two did not. Check its memory and disk, or revoke it.

## The log of a running task stays empty

- The agent is older than the server. Update it: live output needs a current agent.
- The program holds its output in a buffer when it does not write to a terminal. Python, for example, needs `PYTHONUNBUFFERED=1`.
- WebAssembly tasks have no live log.

## Task failed with `OutOfFuel`, `TimedOut` or `Trapped`

The sandbox stopped it. See [Runtime and sandbox](runtime-and-sandbox.md#outcomes).

- `TimedOut`: raise `--timeout-secs` or use a smaller `--batch`.
- `Trapped` with `forcing trap when growing memory`: raise `--memory-mb`.
- `OutOfFuel`: only appears if you set a custom fuel limit.
- `Exited(n)`: your module returned a non-zero exit code. Check its argument handling.

## `unknown flag` or argument errors from the module

`--args` is split on whitespace and passed to the module in order. The first element is `argv[0]`. For the example task the value is `image-resize /in /out 256`.

## `no files in <dir>`

`submit` sends the files directly inside `--input`. It skips subdirectories and hidden files.

## `failed to compile module` or invalid module

- Build for `wasm32-wasip1`, not `wasm32-unknown-unknown`.
- Make sure the file is the final `.wasm` from `target/wasm32-wasip1/release/`.
- Modules that use the Component Model or WASI preview 2 are not supported by the current contract.

## Build errors

| Error | Fix |
|---|---|
| `rustc 1.xx is not supported` | Install Rust 1.98 or newer with `rustup update` |
| `can't find crate for std` when building the task | Run `rustup target add wasm32-wasip1` |
| Very long first build | Normal. Wasmtime compiles for several minutes the first time |
| Linker errors when cross-compiling | See [Deployment](deployment.md#cross-compiling-to-windows-from-macos-or-linux) |

## Results look wrong or missing

- Check the job with `GET /v1/jobs/{id}`: a task marked `failed` has no outputs.
- Output files are uploaded only when a task succeeds, and only files directly inside `/out` (not subdirectories).
- With `--state memory`, as in the container image, a restart of the server loses jobs and results. Submit them again.

## Still stuck

Collect the server log, the agent log and the output of `synapse nodes`, and open an issue.
