# Pipeline examples

Real pipelines for `synapse workflow`. They build and test this repository, so they run as they are. To use one for your project, change the clone address and the commands.

## Run

Start a server, create a cluster and add an agent:

```bash
synapse server --bind 127.0.0.1:7878
```

```bash
synapse token --email you@example.com
export SYNAPSE_TOKEN=syn_admin_...
synapse agent --token "$SYNAPSE_TOKEN" --name builder --concurrency 3
```

In another terminal, with the same `SYNAPSE_TOKEN`:

```bash
synapse workflow examples/pipelines/sharded-tests.yml
```

The command prints the log of each job and exits with an error when a job fails. For agents on other machines, see [Deployment](../../docs/deployment.md).

| File | What it does | The agent needs |
|---|---|---|
| [`sharded-tests.yml`](sharded-tests.yml) | Splits the Python SDK tests into three shards | Docker |
| [`matrix-versions.yml`](matrix-versions.yml) | Runs the same tests on Python 3.9, 3.11 and 3.13 | Docker |
| [`matrix-os.yml`](matrix-os.yml) | Runs Rust tests on Linux, macOS and Windows | Git and Rust on one agent of each system |
| [`web-build.yml`](web-build.yml) | Builds the Next.js app of [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud) | Docker, 2 GB free |
| [`docker-image.yml`](docker-image.yml) | Builds the Synapse image and runs it | Git and Docker |
| [`build-test-package.yml`](build-test-package.yml) | Build, then two test shards, then a Python wheel | Docker |

The shard that gets `test_server.py` reports its tests as skipped, because they need a `synapse` binary in `SYNAPSE_BIN`.

Every job with `image` also runs without Docker if you delete its `image` line. It then uses the tools installed on the agent (`git`, `python`, or `npm`) in the [shell of the agent](../../docs/workflows.md#one-workflow-on-every-system), on Linux, macOS and Windows.

## Call Synapse from your CI

Synapse does not read GitHub Actions files or Jenkinsfiles. Your CI stays in charge of triggers and calls `synapse workflow`, which runs the jobs on your machines.

| File | Copy it to |
|---|---|
| [`github-actions/synapse.yml`](github-actions/synapse.yml) | `.github/workflows/synapse.yml` |
| [`jenkins/Jenkinsfile`](jenkins/Jenkinsfile) | `Jenkinsfile` |

Both use [`ci/commit.yml`](ci/commit.yml), a workflow that tests one commit. Workflow files have no variables, so the CI replaces `@REPOSITORY@` and `@COMMIT@` before it submits the file. Copy `ci/commit.yml` too and put your own commands in it.

To try it without a CI:

```bash
sed -e "s|@REPOSITORY@|synapseclouddev/synapse|g" -e "s|@COMMIT@|$(git rev-parse origin/master)|g" \
  examples/pipelines/ci/commit.yml > synapse-ci.yml
synapse workflow synapse-ci.yml
```

Setup:

- The runner or Jenkins agent needs Docker and a network path to the Synapse server. It runs the CLI from `ghcr.io/synapseclouddev/synapse`.
- A server on the same machine as the runner is not reachable as `127.0.0.1` from inside the container. Use the machine's network address.
- GitHub Actions: set the variable `SYNAPSE_SERVER` and the secret `SYNAPSE_TOKEN`.
- Jenkins: set `SYNAPSE_SERVER` as a global environment variable and add a secret text credential with the ID `synapse-admin-token`.
- The repository must be public. The agents clone it without credentials.

The admin token can run any command on your agents, and Synapse has no TLS. Keep the server on a trusted network, and never run these pipelines for pull requests from forks.

## What the workflow format does not support

The fields are `jobs`, `needs`, `runs-on`, `avoid`, `tolerates`, `image`, `shell`, `memory`, `cpu`, `shards`, `timeout-secs`, `retries` and `steps[].run`. Any other key is an error.

- No `on`, `name`, `uses`, `env`, `if`, `shell`, `working-directory` or `continue-on-error`.
- No `strategy.matrix`. Write one job per variant and share the steps with a YAML anchor, as in the matrix examples.
- No artifacts or cache. Each job starts in an empty directory, so each one clones again. To keep a file, upload it from the job that creates it.
- No secrets. A value written into a workflow file is visible in the task.
- No services, retries or job outputs.
- All `run` lines of a job are trimmed and joined with `&&`. Heredocs, `if` blocks over several lines, lines ending in `\` and `#` comments inside `run` do not work.
