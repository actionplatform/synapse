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
| `memory` | none | Memory the job needs, `512m` or `8g`. Only agents with that much free run it; with `image` it is also the container limit |
| `shards` | `1` | Copies of the job, spread over free agents. Each gets `SYNAPSE_SHARD` (from 1) and `SYNAPSE_SHARDS` |
| `timeout-secs` | `3600` | The job is killed after this time |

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

With `image` the same job behaves the same on Windows, macOS and Linux. Without it the command runs on the host shell, where Windows uses `%SYNAPSE_SHARD%` instead of `$SYNAPSE_SHARD`.

## Labels

Every agent has its operating system as a label (`windows`, `linux`, `macos`). An agent with `--allow-shell` also gets `docker` when `docker version` works. Add your own with `--label`, repeatable.

## Limits

- The CLI drives the workflow. If you stop it, queued jobs stay on the server and later jobs are not sent.
- Each job starts in an empty temporary directory that is deleted afterwards. Files do not pass between jobs.
- The CLI prints logs when a job finishes. While a task runs, its output is available from [`GET /v1/tasks/{id}/log`](protocol-api.md#get-v1tasksidlog).
- A failed job is not retried, and jobs that need it are skipped.
