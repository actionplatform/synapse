# Workflows

A workflow is a YAML file with jobs that run shell commands on your agents. Jobs without a dependency between them run at the same time, on whichever agent is free.

Start from the [pipeline examples](https://github.com/synapseclouddev/synapse/tree/master/examples/pipelines): sharded tests, matrices, web and Docker builds, GitHub Actions and Jenkins.

Every `synapse agent` runs commands, without a sandbox. Read [Security](security.md) first.

```yaml
jobs:
  lib:
    steps:
      - run: git clone --depth 1 https://github.com/you/lib . && npm ci && npm test

  web:
    runs-on: docker
    steps:
      - run: docker build -t web https://github.com/you/web.git

  report:
    needs: [lib, web]
    steps:
      - run: echo all good
```

```bash
synapse workflow --server http://192.168.1.10:7878 --token "$ADMIN" ci.yml
```

[The server runs the workflow](#the-server-runs-the-workflow): you can stop the command, and it goes on.

`synapse workflow` and the **Workflows** page of the dashboard also run [GitHub Actions workflows and Jenkinsfiles](#github-actions-and-jenkins).

## Fields

| Field | Default | Description |
|---|---|---|
| `steps[].run` | required | Command lines. All lines of a job are joined with `&&` and run in one directory |
| `needs` | none | Job or list of jobs that must succeed first |
| `runs-on` | any | Label or list of labels the agent must have |
| `requires` | none | Tool or list of tools the machine must have. See [Tools](#tools) |
| `avoid` | none | Label or list of labels the agent must not have. See [Choosing the nodes](#choosing-the-nodes) |
| `tolerates` | none | Name or list of names of [taints](#nodes-that-refuse-jobs) the job accepts |
| `image` | none | Container image. The job runs inside it with `sh -ec`, on an agent with Docker, with at most 4096 processes and threads |
| `shell` | `sh` | `sh`, or `cmd` for commands written for the Windows command interpreter. `cmd` jobs go only to Windows agents and cannot have `image` |
| `memory` | none | Memory the job needs, `512m` or `8g`. With `image` it is also the container limit. See [Memory and CPU](#memory-and-cpu) |
| `cpu` | none | CPUs the job needs, such as `0.5` or `2` |
| `disk` | none | Free disk the machine must have when the job starts, `512m` or `20g`. See [Free disk](#free-disk) |
| `shards` | `1` | Copies of the job, spread over free agents. Each gets `SYNAPSE_SHARD` (from 1) and `SYNAPSE_SHARDS` |
| `timeout-secs` | `3600` | The job is killed after this time |
| `retries` | `0` | Times each shard runs again after a failure, at most 10. See [Retries](#retries) |
| `cache` | none | Name of a folder that stays on the machine between jobs. See [Cache](#cache) |
| `artifacts` | none | Pattern or list of patterns of the files the job leaves, such as `dist/*`. See [Files between jobs](#files-between-jobs) |
| `files-from` | none | Name or list of names of jobs in `needs` whose files this job reads |

## The server runs the workflow

The CLI sends the whole file once. The server starts each job when the ones it needs succeed, skips it when one of them fails, and keeps going until the last one ends, with nobody connected.

```bash
synapse workflow --detach ci.yml   # prints the id and returns
synapse workflows                  # the recent ones
synapse workflows wf-1767225600000 # the jobs of one
synapse cancel wf-1767225600000    # stops it
```

- Without `--detach` the command follows the workflow. `Ctrl+C` stops only the command.
- **Cancel** kills the commands that are running, within about 10 seconds, and starts nothing else.
- The server continues its workflows after a restart. A job that was running at that moment [goes on](scheduling-and-reliability.md#server-restarts) if its node is still there. A server that [keeps its state in memory](deployment.md#where-the-state-is-kept), as the container image does by default, loses them.
- A job that finds the queue full waits and starts later. A job that no node can run is refused when you send the workflow, unless no node is connected: then it waits for the first one.
- A finished workflow is kept as long as its [jobs](deployment.md#limits). Releasing a task from quarantine does not start the jobs that were skipped because of it.

This needs a server newer than 0.6.0. Commands of earlier versions still work with it, but they send the jobs one by one and must stay open, and so does the **Workflows** page of the dashboard.

## Cache

A job starts in an empty folder. With `cache`, it also gets a folder that stays on the machine, so the next job there does not download its dependencies again:

```yaml
jobs:
  test:
    cache: rust
    steps:
      - run: CARGO_HOME="$SYNAPSE_CACHE/cargo" cargo test
```

`SYNAPSE_CACHE` holds the path of the folder. pip, uv, npm, Yarn and Go use it without any setting, through their own variables such as `PIP_CACHE_DIR`. A variable that the job sets itself wins.

- Each machine has its own cache for each cluster and name. A job on another machine starts with the cache of that machine, which may be empty. A cache saves time; it does not pass files between jobs.
- Jobs in a container have a cache apart from the one of the jobs outside, even with the same name.
- Two jobs with the same cache can run at once on one machine. Package managers allow that. Other files need a lock of your own.
- The caches of all clusters of a machine take at most 20 GiB, and never more than half of the disk that is free without them. Above that the agent deletes the caches used longest ago, at most once an hour, or every five minutes when less than 2 GiB are free. What another cluster left there goes after 30 days without use. On Linux, files that a container made as another user are deleted through a container of the same image. When that fails, the log of the agent names the folder that stays.
- The folder is `cache`, beside the [key file](security.md) of the agent. It can be deleted when no job runs.

## Files between jobs

A job leaves the files that match its `artifacts`. A later job names it in `files-from` and finds them in `needs/<job>/<shard>/`, on whatever machine it runs:

```yaml
jobs:
  test:
    shards: 4
    artifacts: report.xml
    steps:
      - run: ./run-tests.sh --part "$SYNAPSE_SHARD/$SYNAPSE_SHARDS" --report report.xml
  report:
    needs: test
    files-from: test
    steps:
      - run: ls needs/test/1/report.xml needs/test/4/report.xml
```

- The shards count from 1, and a job without `shards` leaves its files in `needs/<job>/1/`.
- The files also stay as outputs of the task until the retention time ends, so they can be downloaded.
- The server keeps the files of a job for as long as a job that has not started will read them. They count in the [storage of the cluster](deployment.md#limits).
- The copies that a job received from earlier jobs are deleted when the workflow ends. When a client was sending a project in the 2 minutes before that, they stay until `synapse free`, or until the room is needed.
- `synapse free <id>` deletes the files of a finished workflow or job before the retention time ends. Its logs stay.
- A program loses its executable bit on the way. Run `chmod +x` first.
- A skipped job leaves nothing. A failed one leaves the files it made.

## Containers and shards

```yaml
jobs:
  test:
    image: node:22
    shards: 4
    steps:
      - run: git clone --depth 1 https://github.com/you/web . && npm ci
      - run: npx jest --shard=$SYNAPSE_SHARD/$SYNAPSE_SHARDS
```

With `image` a job uses the same tools on Windows, macOS and Linux.

## Memory and CPU

```yaml
jobs:
  build:
    memory: 4g
    cpu: 2
    steps:
      - run: make -j2
```

A node takes the job only when what it asks for, added to what the jobs it is running asked for, fits in the machine. If the machine is busy with something else and another node has room, the job [goes to the other one](scheduling-and-reliability.md#placement). Shards ask for this amount each.

It is a reservation: a job can use more CPU than it asked for. A job that asks for nothing goes anywhere, and a machine that is almost full [starts such jobs slowly](scheduling-and-reliability.md#placement). Ask for memory and CPUs in heavy jobs, or too many may run at once on one machine. The server must be newer than 0.6.0 for `cpu`: an older one ignores it.

## Free disk

```yaml
jobs:
  test:
    disk: 20g
    steps:
      - run: cargo test
```

The job starts only on a machine that reports this much free disk where its jobs run. It waits while no machine has it, and is refused when no disk of the cluster is that large. `synapse describe` shows what each machine lacks.

What a running job asked for stays set aside until it ends, even after it wrote its files, so two large jobs do not fill one disk together. Nothing stops a job that writes more than it asked for. An older server refuses a file with `disk`, and ignores `--disk-mb`.

## Retries

```yaml
jobs:
  deploy:
    retries: 2
    steps:
      - run: ./deploy.sh
```

Without `retries` a job that fails is not repeated. With it, a shard that fails or times out runs again, on any node that can take it, after a [wait](scheduling-and-reliability.md#wait-between-attempts) that grows. The jobs that need it start only when it succeeds. Ask for retries only when the steps can safely run twice.

A shard whose node was lost or revoked goes to another node, with or without `retries`, so its steps [may run again](scheduling-and-reliability.md#lost-nodes).

The server must be newer than 0.6.0: an older one drops the field, and the job runs once.

## One workflow on every system

Without `image` each agent picks the shell of its system, with nothing to configure:

| Agent | Shell | Tools |
|---|---|---|
| Linux | `sh` of the system | The ones installed, GNU on most distributions |
| macOS | `sh` of the system | The BSD ones of macOS |
| Windows | `busybox.exe`, installed beside `synapse.exe` | The ones in BusyBox: `sleep`, `grep`, `sed`, `awk`, `find`, `tar`, `gzip` and many more |

Variables, `$(...)`, pipes, loops, redirections, `/dev/null`, `/tmp` and exit codes work the same on all three. Prefer `$TMPDIR` or `mktemp` for large files: on a Linux machine that keeps `/tmp` in memory, the agent sets `TMPDIR` to a folder on the disk that is deleted with the job, unless the job sets it. On Windows the agent creates `\tmp` on the drive of its temporary directory, normally `C:\tmp`.

What stays different:

- Options that only GNU tools have. On macOS `sed -i` needs a suffix (`sed -i ''`), `date -d`, `readlink -f` on old versions, `stat -c` and `grep -P` are missing. BusyBox has the common options only. Options from the POSIX standard work everywhere.
- Bash syntax, such as arrays. The shell is `sh`; on Windows `bash` also starts the BusyBox shell.
- Programs. The shell does not bring `git`, `node`, `python` or `docker`: the machine must have them.
- On Windows `uname -s` prints `Windows_NT`, `chmod` does not change who can use a file, and paths look like `C:/Users/you`.

Use `image` when a job needs the exact same tools everywhere, or `runs-on` to choose the system.

A job written for the Windows command interpreter says so:

```yaml
jobs:
  legacy:
    shell: cmd
    steps:
      - run: echo %SYNAPSE_SHARD% of %SYNAPSE_SHARDS%
```

The server must be 0.5.1 or newer: an older one drops the field, and the job runs in `sh`.

## Labels

Every agent has its operating system as a label (`windows`, `linux`, `macos`). An agent also gets `docker` while `docker version` works: it checks every minute and after a container task fails, so the label follows Docker without a restart. Add your own with `--label`, repeatable.

## Tools

Every agent looks for `cargo`, `cmake`, `dotnet`, `gcc`, `git`, `go`, `java`, `make`, `maven`, `node`, `php`, `python` and `ruby`, with their versions, and looks again while it runs. `synapse nodes` and the dashboard show them. A job that names them in `requires` goes only to a machine that has all of them:

```yaml
jobs:
  build:
    requires: [go, git]
    steps:
      - run: go build ./...
```

When no machine has a tool, the job is refused with `the tool go is missing`, or waits for one. A name outside the list is an error. Nothing is inferred from the command: a job with no `requires` may go to any machine. An agent of an earlier version reports no tools and takes no job that requires one, and a server of an earlier version ignores `requires`.

Versions are shown and not matched. A missing tool is never installed by a job; the owner can [install it](cli-reference.md#synapse-install-key-tool).

## Choosing the nodes

```yaml
jobs:
  train:
    runs-on: gpu
    avoid: on-battery
    steps:
      - run: ./train.sh
  deploy:
    runs-on: node:office-mac
    steps:
      - run: ./deploy.sh
```

`runs-on` and `avoid` take the labels of agents, and two that need no configuration:

| Label | Matches |
|---|---|
| `node:<name>` | The agent with this name |
| `on-battery`, only in `avoid` | A machine that is running on its battery now. The job waits until it is plugged in, or goes to another node |

### Nodes that refuse jobs

`--taint` keeps jobs away from an agent, except those that name it in `tolerates`:

```bash
synapse agent --token "$JOIN" --taint gpu         # only jobs with `tolerates: gpu`
synapse agent --token "$JOIN" --taint on-battery  # no new job while on battery
```

`tolerates` allows the node, and does not ask for it: add `runs-on` when the job must run there. Losing power does not stop a job that already started. The agent reads the power source on Windows, macOS and Linux.

The server and the agent must be newer than 0.6.0: an earlier server ignores these fields.

To take a machine away for a while, [drain it](cli-reference.md#synapse-drain-key): it finishes its jobs and gets no new one.

## GitHub Actions and Jenkins

The **Workflows** page of the dashboard reads a GitHub Actions workflow or a declarative Jenkinsfile and runs it on your nodes. Paste it or press **Open file**: the page recognizes the format. `synapse workflow` in the CLI [reads the same files](#from-the-command-line). The server translates for the page, and the command translates on your machine.

The page is the editor and, under it, the graph of the jobs: one node for each job, with a line from each job it needs. Jobs of a matrix show their values. While a run goes on, the nodes show its state. Click a node to see its command and its log. **Recent runs** at the top opens an earlier one.

When the pipeline needs the code (a checkout, a `./` action or reusable workflow, the automatic checkout of Jenkins, or the branch), a field appears beside **Run workflow**. Write `owner/name` or a Git URL, followed by `#` and the branch, tag or commit when it is not the default one. Nodes clone it with the Git access they already have, and the page remembers it.

A line under the editor, such as `2 things work differently`, opens what changes on your nodes. Nothing is left out without being listed there:

| List | Meaning |
|---|---|
| Not supported, left out | Steps or jobs that will not run |
| Works differently | What runs with another behavior |
| Downloaded and run on your nodes | The actions, tools and container images of other people. Read [Security](security.md#actions-of-other-people) |

When something is left out or downloaded, **Run workflow** stays off until you agree.

The server runs the translated jobs, so you can close the page.

### From the command line

```bash
synapse workflow --repository owner/name --ref main --input version=1.2 --accept .github/workflows/ci.yml
```

The command prints what is left out, what works differently and what is downloaded. When something is left out or downloaded, it stops unless you pass `--accept`. `--repository` and `--ref` are the field beside **Run workflow**, and `--input` sets an input of `workflow_dispatch` or a parameter of Jenkins.

### What a node needs

| For | The node must have |
|---|---|
| Any pipeline | A `synapse agent` |
| Checkout and actions | `git`. On Windows install [Git for Windows](https://git-scm.com/download/win): it also brings the real `bash` that `bash` steps use |
| `setup-python`, `setup-node`, JavaScript actions | `curl`, which Windows 10 and macOS already have, and access to the internet |
| `container`, `services`, Docker actions, Docker agents | Docker, so the agent has the label `docker` |
| Everything else a step calls | The program, installed. The images of GitHub bring hundreds of tools that your nodes do not have |

### GitHub Actions

| Feature | Support |
|---|---|
| `jobs`, `needs`, `if`, `outputs`, `timeout-minutes`, `continue-on-error` | Yes |
| `strategy.matrix` with `include` and `exclude` | Yes. A matrix made from the outputs of another job is not. A failure does not stop the other jobs, and `max-parallel` has no effect |
| `env` and `defaults` | Yes, on the workflow, the job and the step |
| Expressions | All operators, `contains`, `startsWith`, `endsWith`, `format`, `join`, `toJSON`, `fromJSON`, `hashFiles`, `success`, `failure`, `always` and `cancelled`, with the contexts `github`, `env`, `matrix`, `strategy`, `inputs`, `needs`, `steps`, `job` and `runner` |
| `run` with `shell` and `working-directory` | `bash`, `sh`, `pwsh`, `powershell`, `cmd`, `python` and `command {0}` |
| `GITHUB_ENV`, `GITHUB_OUTPUT`, `GITHUB_PATH`, `GITHUB_STATE`, `GITHUB_STEP_SUMMARY` | Yes. The summary is printed at the end of the log |
| `runs-on` | `ubuntu-*` is any node, `windows-*` a Windows node and `macos-*` a macOS node. Other names are labels of your agents. A job that uses `sudo` or a Linux package manager goes to a Linux node, and one that calls `docker` to a node with Docker |
| `container` and `services` | The image and `env` of a container; the image, `env`, `ports`, `volumes` and `options` of services. Not both in one job |
| `actions/checkout` | Yes, with submodules, `ref`, `path`, `repository` and `fetch-depth` |
| `actions/setup-python`, `actions/setup-node` | Yes, without the caches and registries |
| `actions/cache` | Does nothing: translated pipelines do not use the [cache](#cache) |
| Other JavaScript, composite and Docker actions | They run for real, at the ref written in the file, with their inputs, state and `post` steps |
| Actions and reusable workflows of the repository (`./`) | Yes, when the repository is public on GitHub |
| `workflow_dispatch` inputs | Yes, as fields under the editor, in **inputs** |
| `actions/upload-artifact`, `actions/download-artifact` | No: the translation does not use the [files between jobs](#files-between-jobs) |
| CodeQL, Pages, attestations, dependency review | No: they need services of GitHub |

`secrets`, `vars` and `github.token` are empty, `github.event_name` is `workflow_dispatch`, and other fields of `github.event` are empty. An action that needs a token of GitHub fails. `permissions`, `concurrency` and the rules of an `environment` have no effect.

### Jenkins

Only declarative pipelines, the ones with `pipeline { }` at the top. **Scripted Jenkinsfiles, with `node { }` at the top, are not supported**, and neither is Groovy code inside `script { }` beyond what this table names.

| Feature | Support |
|---|---|
| `agent` | `any`, `none`, `label`, `node` and `docker` with an image. A label with `\|\|` and `dockerfile` are not |
| `stages`, `parallel`, `matrix` with `excludes` | Yes. Stages that share an agent run in one directory on one node. Stages with their own agent become separate jobs, in a new directory |
| `environment`, `parameters` | Yes. `credentials()` is not |
| `when` | `branch`, `environment`, `equals`, `not`, `allOf`, `anyOf` and simple `expression` |
| `post` | `always`, `success`, `failure`, `unsuccessful` and `cleanup` |
| `sh`, `bat`, `powershell`, `pwsh` | Yes, without `returnStdout` and `returnStatus`. `bat` and `powershell` need a Windows node |
| `echo`, `checkout scm`, `git`, `dir`, `withEnv`, `retry`, `catchError`, `warnError`, `error`, `sleep`, `writeFile`, `deleteDir`, `cleanWs`, `if` | Yes |
| `timeout`, `lock`, `timestamps` | The steps inside run, without the limit or the lock |
| `tools` | Installs nothing: the node must have the tools |
| `input`, `junit`, `archiveArtifacts`, `stash`, `withCredentials`, shared libraries and steps of plugins | No |

### Limits of translated pipelines

- A workflow becomes at most 256 jobs, and a server keeps 100 jobs of a cluster by default. For a larger matrix raise [`--max-cluster-jobs`](deployment.md#limits).
- Each job starts in a new directory, with its own home directory, that is deleted afterwards. Python, Node.js and uv stay in `~/.synapse/tools` on the node, so the next run does not download them.
- A job that is killed at its time limit can leave its service containers running. Remove them with `docker rm -f`.
- `cmd` and `bat` steps work with any version of the server.

## Limits

- A workflow has at most as many jobs as the server keeps for a cluster, 100 by default. See [`--max-cluster-jobs`](deployment.md#limits).
- Each job starts in an empty temporary directory that is deleted afterwards. Only [`artifacts` and `files-from`](#files-between-jobs) pass files between jobs, and only [`cache`](#cache) keeps a folder.
- The CLI prints logs when a job finishes. While a task runs, its output is available from [`GET /v1/tasks/{id}/log`](protocol-api.md#get-v1tasksidlog).
- A failed job is not retried without `retries`, and jobs that need it are skipped.
