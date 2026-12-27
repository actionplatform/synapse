# Workflows

A workflow is a YAML file with jobs that run shell commands on your agents. Jobs without a dependency between them run at the same time, on whichever agent is free.

Start from the [pipeline examples](https://github.com/actionplatform/synapse/tree/master/examples/pipelines): sharded tests, matrices, web and Docker builds, GitHub Actions and Jenkins.

Agents must be started with `--allow-shell`. Read [Security](security.md) first.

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

## Fields

| Field | Default | Description |
|---|---|---|
| `steps[].run` | required | Command lines. All lines of a job are joined with `&&` and run in one directory |
| `needs` | none | Job or list of jobs that must succeed first |
| `runs-on` | any | Label or list of labels the agent must have |
| `image` | none | Container image. The job runs inside it with `sh -ec`, on an agent with Docker |
| `shell` | `sh` | `sh`, or `cmd` for commands written for the Windows command interpreter. `cmd` jobs go only to Windows agents and cannot have `image` |
| `memory` | none | Memory the job needs, `512m` or `8g`. Only agents with that much free run it; with `image` it is also the container limit |
| `shards` | `1` | Copies of the job, spread over free agents. Each gets `SYNAPSE_SHARD` (from 1) and `SYNAPSE_SHARDS` |
| `timeout-secs` | `3600` | The job is killed after this time |
| `retries` | `0` | Times each shard runs again after a failure or a lost node, at most 10. See [Retries](#retries) |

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

## Retries

```yaml
jobs:
  deploy:
    retries: 2
    steps:
      - run: ./deploy.sh
```

Without `retries` a job runs once, so nothing is repeated unless you ask. With it, a shard that fails, times out or is lost with its node runs again, on any node that can take it, after a [wait](scheduling-and-reliability.md#wait-between-attempts) that grows. The jobs that need it start only when it succeeds. Ask for retries only when the steps can safely run twice.

The server must be newer than 0.6.0: an older one drops the field, and the job runs once.

## One workflow on every system

Without `image` each agent picks the shell of its system, with nothing to configure:

| Agent | Shell | Tools |
|---|---|---|
| Linux | `sh` of the system | The ones installed, GNU on most distributions |
| macOS | `sh` of the system | The BSD ones of macOS |
| Windows | `busybox.exe`, installed beside `synapse.exe` | The ones in BusyBox: `sleep`, `grep`, `sed`, `awk`, `find`, `tar`, `gzip` and many more |

Variables, `$(...)`, pipes, loops, redirections, `/dev/null`, `/tmp` and exit codes work the same on all three. On Windows the agent creates `\tmp` on the drive of its temporary directory, normally `C:\tmp`.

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

Every agent has its operating system as a label (`windows`, `linux`, `macos`). An agent with `--allow-shell` also gets `docker` when `docker version` works. Add your own with `--label`, repeatable.

## Limits

- The CLI drives the workflow. If you stop it, queued jobs stay on the server and later jobs are not sent.
- Each job starts in an empty temporary directory that is deleted afterwards. Files do not pass between jobs.
- The CLI prints logs when a job finishes. While a task runs, its output is available from [`GET /v1/tasks/{id}/log`](protocol-api.md#get-v1tasksidlog).
- A failed job is not retried without `retries`, and jobs that need it are skipped.
