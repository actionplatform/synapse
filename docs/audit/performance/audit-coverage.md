# Audit coverage

Commit read: `3cd5854`. The list was checked against `git ls-tree -r 3cd5854`: every tracked file has exactly one state below, and no file is missing.

## Totals

| Item | Files | Lines |
|---|---|---|
| Identified | 504 | 85,610 |
| Analysed | 373 | 64,387 |
| Pending | 0 | 0 |
| Excluded, with a reason | 131 | 21,223 |

- Analysed share of all tracked files: 74.0% of the files, 75.2% of the lines.
- Analysed share of the files that are not excluded: 100%.
- Lines are newline characters. Binary files count as zero lines.
- Lock files were parsed by a script, not read line by line.

## Modules

| Module | Identified | Analysed | Excluded | Lines analysed | Part | State |
|---|---|---|---|---|---|---|
| .github | 19 | 18 | 1 | 990 | infrastructure | Done |
| client/agent | 20 | 20 | 0 | 4,247 | client | Done |
| client/bench | 2 | 2 | 0 | 333 | client | Done |
| client/cli | 5 | 5 | 0 | 1,664 | client | Done |
| client/desktop | 24 | 18 | 6 | 9,005 | client | Done |
| client/runtime | 4 | 4 | 0 | 542 | client | Done |
| docs | 31 | 31 | 0 | 4,405 | infrastructure | Done |
| examples | 13 | 13 | 0 | 475 | client | Done |
| packaging | 7 | 5 | 2 | 288 | infrastructure | Done |
| root files | 14 | 14 | 0 | 5,612 | infrastructure | Done |
| sdk | 15 | 15 | 0 | 1,402 | client | Done |
| server/Cargo.toml | 1 | 1 | 0 | 32 | server | Done |
| server/src | 53 | 46 | 7 | 6,062 | server | Done |
| server/tests | 33 | 33 | 0 | 5,897 | server | Done |
| shared/core | 243 | 128 | 115 | 19,533 | server | Done |
| shared/link | 6 | 6 | 0 | 812 | client | Done |
| shared/protocol | 10 | 10 | 0 | 2,244 | client | Done |
| shared/telemetry | 3 | 3 | 0 | 313 | client | Done |
| tests | 1 | 1 | 0 | 531 | client | Done |

## Excluded

| Path | Files | Reason |
|---|---|---|
| `shared/core/tests/fixtures/` | 115 | Input and expected output of the translator tests, no product code |
| `server/src/worker/vendor/` | 7 | Third-party signature and hash libraries and their licences |
| `client/desktop/icons/` | 5 | Binary images |
| `client/desktop/package-lock.json` | 1 | Generated lock file of one development tool |
| `packaging/windows/busybox/` | 2 | Third-party program, pinned by checksum, and its licence |
| `.github/assets/logo-light.svg` | 1 | Image, same as the dark variant that was read |

## Limits

- The code was read, not run. No build, test, profile or load test was made for the audit.
- The few measurements come from one development machine under load, from the registry, from release assets and from CI. See [benchmarks.md](benchmarks.md).
- Behaviour on Windows, Linux and Android was read in the code only.
- CLI-002 was not reproduced. It needs Linux with rootful Docker.
- The dashboard is in another repository and was not audited. Only the poll intervals of the pinned version were looked at (CLI-043). See [frontend-analysis.md](frontend-analysis.md).
- The production server, its database and its host were not inspected.
- Pull requests that were open were read for their effect on the findings, not reviewed in full.
- The default branch moved after the snapshot. Changes merged later were checked only where [findings.md](findings.md) says so.

## Files

| File | Module | Lines | State |
|---|---|---|---|
| `.dockerignore` | root files | 7 | Analysed |
| `.gitattributes` | root files | 23 | Analysed |
| `.github/actions/release-attach/action.yml` | .github | 28 | Analysed |
| `.github/actions/release-tag/action.yml` | .github | 36 | Analysed |
| `.github/assets/logo-dark.svg` | .github | 1 | Analysed |
| `.github/assets/logo-light.svg` | .github | 1 | Excluded |
| `.github/workflows/browser-worker.yml` | .github | 37 | Analysed |
| `.github/workflows/cli-build.yml` | .github | 79 | Analysed |
| `.github/workflows/conventional-commit.yml` | .github | 18 | Analysed |
| `.github/workflows/desktop-bundle.yml` | .github | 120 | Analysed |
| `.github/workflows/desktop.yml` | .github | 95 | Analysed |
| `.github/workflows/docker-publish.yml` | .github | 99 | Analysed |
| `.github/workflows/e2e.yml` | .github | 41 | Analysed |
| `.github/workflows/gitflow.yml` | .github | 16 | Analysed |
| `.github/workflows/lint.yml` | .github | 32 | Analysed |
| `.github/workflows/python-sdk.yml` | .github | 45 | Analysed |
| `.github/workflows/release-downloads.yml` | .github | 136 | Analysed |
| `.github/workflows/tests.yml` | .github | 41 | Analysed |
| `.github/workflows/trivy.yml` | .github | 45 | Analysed |
| `.github/workflows/windows-installer.yml` | .github | 80 | Analysed |
| `.github/workflows/windows-shell.yml` | .github | 41 | Analysed |
| `.gitignore` | root files | 4 | Analysed |
| `AGENTS.md` | root files | 13 | Analysed |
| `CHANGELOG.md` | root files | 277 | Analysed |
| `Cargo.lock` | root files | 4655 | Analysed |
| `Cargo.toml` | root files | 26 | Analysed |
| `Dockerfile` | root files | 24 | Analysed |
| `LAST_VERSION` | root files | 1 | Analysed |
| `LICENSE` | root files | 202 | Analysed |
| `README.md` | root files | 293 | Analysed |
| `SECURITY.md` | root files | 20 | Analysed |
| `client/agent/Cargo.toml` | client/agent | 24 | Analysed |
| `client/agent/src/battery.rs` | client/agent | 102 | Analysed |
| `client/agent/src/cache.rs` | client/agent | 298 | Analysed |
| `client/agent/src/control.rs` | client/agent | 229 | Analysed |
| `client/agent/src/device.rs` | client/agent | 65 | Analysed |
| `client/agent/src/docker.rs` | client/agent | 126 | Analysed |
| `client/agent/src/files.rs` | client/agent | 163 | Analysed |
| `client/agent/src/follow.rs` | client/agent | 85 | Analysed |
| `client/agent/src/heartbeat.rs` | client/agent | 106 | Analysed |
| `client/agent/src/install.rs` | client/agent | 280 | Analysed |
| `client/agent/src/labels.rs` | client/agent | 83 | Analysed |
| `client/agent/src/lib.rs` | client/agent | 691 | Analysed |
| `client/agent/src/modules.rs` | client/agent | 63 | Analysed |
| `client/agent/src/pause.rs` | client/agent | 56 | Analysed |
| `client/agent/src/project.rs` | client/agent | 203 | Analysed |
| `client/agent/src/server.rs` | client/agent | 167 | Analysed |
| `client/agent/src/shell.rs` | client/agent | 823 | Analysed |
| `client/agent/src/throttle.rs` | client/agent | 161 | Analysed |
| `client/agent/src/tools.rs` | client/agent | 395 | Analysed |
| `client/agent/src/usage.rs` | client/agent | 127 | Analysed |
| `client/bench/Cargo.toml` | client/bench | 10 | Analysed |
| `client/bench/src/main.rs` | client/bench | 323 | Analysed |
| `client/cli/Cargo.toml` | client/cli | 23 | Analysed |
| `client/cli/src/account.rs` | client/cli | 175 | Analysed |
| `client/cli/src/key.rs` | client/cli | 147 | Analysed |
| `client/cli/src/main.rs` | client/cli | 1084 | Analysed |
| `client/cli/src/workflow.rs` | client/cli | 235 | Analysed |
| `client/desktop/.gitignore` | client/desktop | 4 | Analysed |
| `client/desktop/CHANGELOG.md` | client/desktop | 81 | Analysed |
| `client/desktop/Cargo.lock` | client/desktop | 7229 | Analysed |
| `client/desktop/Cargo.toml` | client/desktop | 34 | Analysed |
| `client/desktop/Info.plist` | client/desktop | 13 | Analysed |
| `client/desktop/LAST_VERSION` | client/desktop | 1 | Analysed |
| `client/desktop/build.rs` | client/desktop | 3 | Analysed |
| `client/desktop/dashboard.ref` | client/desktop | 1 | Analysed |
| `client/desktop/icons/128x128.png` | client/desktop | binary | Excluded |
| `client/desktop/icons/128x128@2x.png` | client/desktop | binary | Excluded |
| `client/desktop/icons/32x32.png` | client/desktop | binary | Excluded |
| `client/desktop/icons/icon.icns` | client/desktop | binary | Excluded |
| `client/desktop/icons/icon.ico` | client/desktop | binary | Excluded |
| `client/desktop/package-lock.json` | client/desktop | 230 | Excluded |
| `client/desktop/package.json` | client/desktop | 10 | Analysed |
| `client/desktop/src/docker.rs` | client/desktop | 168 | Analysed |
| `client/desktop/src/gateway.rs` | client/desktop | 241 | Analysed |
| `client/desktop/src/main.rs` | client/desktop | 123 | Analysed |
| `client/desktop/src/network.rs` | client/desktop | 89 | Analysed |
| `client/desktop/src/session.rs` | client/desktop | 430 | Analysed |
| `client/desktop/src/settings.rs` | client/desktop | 77 | Analysed |
| `client/desktop/src/tests.rs` | client/desktop | 472 | Analysed |
| `client/desktop/tauri.conf.json` | client/desktop | 20 | Analysed |
| `client/desktop/tauri.windows.conf.json` | client/desktop | 9 | Analysed |
| `client/runtime/Cargo.toml` | client/runtime | 11 | Analysed |
| `client/runtime/src/lib.rs` | client/runtime | 246 | Analysed |
| `client/runtime/src/signal.rs` | client/runtime | 145 | Analysed |
| `client/runtime/tests/control.rs` | client/runtime | 140 | Analysed |
| `docs/README.md` | docs | 48 | Analysed |
| `docs/android.md` | docs | 64 | Analysed |
| `docs/architecture.md` | docs | 205 | Analysed |
| `docs/browser-worker.md` | docs | 51 | Analysed |
| `docs/cli-reference.md` | docs | 288 | Analysed |
| `docs/decisions.md` | docs | 135 | Analysed |
| `docs/deployment.md` | docs | 312 | Analysed |
| `docs/desktop.md` | docs | 101 | Analysed |
| `docs/development.md` | docs | 167 | Analysed |
| `docs/features.md` | docs | 72 | Analysed |
| `docs/getting-started.md` | docs | 131 | Analysed |
| `docs/heavy-work.md` | docs | 77 | Analysed |
| `docs/index.json` | docs | 46 | Analysed |
| `docs/privacy.md` | docs | 30 | Analysed |
| `docs/protocol-api.md` | docs | 763 | Analysed |
| `docs/python-sdk.md` | docs | 111 | Analysed |
| `docs/research.md` | docs | 33 | Analysed |
| `docs/roadmap.md` | docs | 79 | Analysed |
| `docs/runtime-and-sandbox.md` | docs | 94 | Analysed |
| `docs/scheduling-and-reliability.md` | docs | 227 | Analysed |
| `docs/security.md` | docs | 209 | Analysed |
| `docs/troubleshooting.md` | docs | 156 | Analysed |
| `docs/tutorial-add-machines.md` | docs | 77 | Analysed |
| `docs/tutorial-connect-assistant.md` | docs | 104 | Analysed |
| `docs/tutorial-first-cluster.md` | docs | 106 | Analysed |
| `docs/tutorial-import-pipelines.md` | docs | 51 | Analysed |
| `docs/tutorial-run-work.md` | docs | 106 | Analysed |
| `docs/tutorial-self-host.md` | docs | 64 | Analysed |
| `docs/tutorials.md` | docs | 16 | Analysed |
| `docs/workflows.md` | docs | 343 | Analysed |
| `docs/writing-tasks.md` | docs | 139 | Analysed |
| `examples/image-resize/Cargo.lock` | examples | 158 | Analysed |
| `examples/image-resize/Cargo.toml` | examples | 18 | Analysed |
| `examples/image-resize/src/main.rs` | examples | 51 | Analysed |
| `examples/pipelines/README.md` | examples | 71 | Analysed |
| `examples/pipelines/build-test-package.yml` | examples | 25 | Analysed |
| `examples/pipelines/ci/commit.yml` | examples | 27 | Analysed |
| `examples/pipelines/docker-image.yml` | examples | 7 | Analysed |
| `examples/pipelines/github-actions/synapse.yml` | examples | 30 | Analysed |
| `examples/pipelines/jenkins/Jenkinsfile` | examples | 32 | Analysed |
| `examples/pipelines/matrix-os.yml` | examples | 14 | Analysed |
| `examples/pipelines/matrix-versions.yml` | examples | 17 | Analysed |
| `examples/pipelines/sharded-tests.yml` | examples | 12 | Analysed |
| `examples/pipelines/web-build.yml` | examples | 13 | Analysed |
| `packaging/windows/busybox/SHA256SUMS` | packaging | 2 | Analysed |
| `packaging/windows/busybox/busybox-LICENSE.txt` | packaging | 348 | Excluded |
| `packaging/windows/busybox/busybox-NOTICE.txt` | packaging | 11 | Analysed |
| `packaging/windows/busybox/busybox.exe` | packaging | binary | Excluded |
| `packaging/windows/check.ps1` | packaging | 61 | Analysed |
| `packaging/windows/linux.yml` | packaging | 13 | Analysed |
| `packaging/windows/synapse.nsi` | packaging | 201 | Analysed |
| `platform.toml` | root files | 64 | Analysed |
| `rustfmt.toml` | root files | 3 | Analysed |
| `sdk/python/.gitignore` | sdk | 4 | Analysed |
| `sdk/python/LAST_VERSION` | sdk | 1 | Analysed |
| `sdk/python/README.md` | sdk | 41 | Analysed |
| `sdk/python/pyproject.toml` | sdk | 15 | Analysed |
| `sdk/python/synapse/__init__.py` | sdk | 25 | Analysed |
| `sdk/python/synapse/cluster.py` | sdk | 273 | Analysed |
| `sdk/python/synapse/errors.py` | sdk | 35 | Analysed |
| `sdk/python/synapse/futures.py` | sdk | 243 | Analysed |
| `sdk/python/synapse/spec.py` | sdk | 203 | Analysed |
| `sdk/python/synapse/tasks.py` | sdk | 46 | Analysed |
| `sdk/python/synapse/transport.py` | sdk | 55 | Analysed |
| `sdk/python/tests/__init__.py` | sdk | 0 | Analysed |
| `sdk/python/tests/test_retries.py` | sdk | 100 | Analysed |
| `sdk/python/tests/test_server.py` | sdk | 267 | Analysed |
| `sdk/python/tests/test_spec.py` | sdk | 94 | Analysed |
| `server/Cargo.toml` | server/Cargo.toml | 32 | Analysed |
| `server/src/account.rs` | server/src | 190 | Analysed |
| `server/src/address.rs` | server/src | 102 | Analysed |
| `server/src/applications.rs` | server/src | 56 | Analysed |
| `server/src/auth.rs` | server/src | 296 | Analysed |
| `server/src/auth/applications.rs` | server/src | 32 | Analysed |
| `server/src/auth/body.rs` | server/src | 66 | Analysed |
| `server/src/auth/signature.rs` | server/src | 61 | Analysed |
| `server/src/auth/tests.rs` | server/src | 19 | Analysed |
| `server/src/database.rs` | server/src | 350 | Analysed |
| `server/src/database/postgres.rs` | server/src | 183 | Analysed |
| `server/src/database/postgres.sql` | server/src | 116 | Analysed |
| `server/src/database/sqlite-2.sql` | server/src | 13 | Analysed |
| `server/src/database/sqlite-3.sql` | server/src | 3 | Analysed |
| `server/src/database/sqlite-4.sql` | server/src | 3 | Analysed |
| `server/src/database/sqlite-5.sql` | server/src | 12 | Analysed |
| `server/src/database/sqlite-6.sql` | server/src | 3 | Analysed |
| `server/src/database/sqlite.rs` | server/src | 151 | Analysed |
| `server/src/database/sqlite.sql` | server/src | 85 | Analysed |
| `server/src/database/statement.rs` | server/src | 294 | Analysed |
| `server/src/database/value.rs` | server/src | 157 | Analysed |
| `server/src/digest.rs` | server/src | 21 | Analysed |
| `server/src/files.rs` | server/src | 102 | Analysed |
| `server/src/grpc.rs` | server/src | 445 | Analysed |
| `server/src/installs.rs` | server/src | 52 | Analysed |
| `server/src/jobs.rs` | server/src | 77 | Analysed |
| `server/src/leases.rs` | server/src | 149 | Analysed |
| `server/src/lib.rs` | server/src | 232 | Analysed |
| `server/src/logs.rs` | server/src | 89 | Analysed |
| `server/src/mail.rs` | server/src | 149 | Analysed |
| `server/src/nodes.rs` | server/src | 187 | Analysed |
| `server/src/routes.rs` | server/src | 104 | Analysed |
| `server/src/tasks.rs` | server/src | 108 | Analysed |
| `server/src/translation.rs` | server/src | 127 | Analysed |
| `server/src/worker.rs` | server/src | 65 | Analysed |
| `server/src/worker/agent.js` | server/src | 294 | Analysed |
| `server/src/worker/client.js` | server/src | 201 | Analysed |
| `server/src/worker/errno.js` | server/src | 23 | Analysed |
| `server/src/worker/files.js` | server/src | 148 | Analysed |
| `server/src/worker/index.html` | server/src | 52 | Analysed |
| `server/src/worker/limits.js` | server/src | 95 | Analysed |
| `server/src/worker/page.js` | server/src | 185 | Analysed |
| `server/src/worker/style.css` | server/src | 168 | Analysed |
| `server/src/worker/task-worker.js` | server/src | 12 | Analysed |
| `server/src/worker/task.js` | server/src | 44 | Analysed |
| `server/src/worker/vendor/noble-ed25519/LICENSE` | server/src | 20 | Excluded |
| `server/src/worker/vendor/noble-ed25519/index.js` | server/src | 983 | Excluded |
| `server/src/worker/vendor/noble-hashes/LICENSE` | server/src | 20 | Excluded |
| `server/src/worker/vendor/noble-hashes/_md.js` | server/src | 266 | Excluded |
| `server/src/worker/vendor/noble-hashes/_u64.js` | server/src | 84 | Excluded |
| `server/src/worker/vendor/noble-hashes/sha2.js` | server/src | 577 | Excluded |
| `server/src/worker/vendor/noble-hashes/utils.js` | server/src | 903 | Excluded |
| `server/src/worker/wasi.js` | server/src | 690 | Analysed |
| `server/src/workflows.rs` | server/src | 51 | Analysed |
| `server/tests/abuse.rs` | server/tests | 104 | Analysed |
| `server/tests/accounts.rs` | server/tests | 313 | Analysed |
| `server/tests/applications.rs` | server/tests | 401 | Analysed |
| `server/tests/cancel.rs` | server/tests | 89 | Analysed |
| `server/tests/common/machine.rs` | server/tests | 100 | Analysed |
| `server/tests/common/mod.rs` | server/tests | 264 | Analysed |
| `server/tests/devices.rs` | server/tests | 114 | Analysed |
| `server/tests/grpc.rs` | server/tests | 256 | Analysed |
| `server/tests/history.rs` | server/tests | 99 | Analysed |
| `server/tests/isolation.rs` | server/tests | 366 | Analysed |
| `server/tests/labels.rs` | server/tests | 65 | Analysed |
| `server/tests/live_log.rs` | server/tests | 142 | Analysed |
| `server/tests/node_limits.rs` | server/tests | 123 | Analysed |
| `server/tests/pause.rs` | server/tests | 154 | Analysed |
| `server/tests/persistence.rs` | server/tests | 451 | Analysed |
| `server/tests/placement.rs` | server/tests | 359 | Analysed |
| `server/tests/projects.rs` | server/tests | 426 | Analysed |
| `server/tests/protocol.rs` | server/tests | 53 | Analysed |
| `server/tests/rate.rs` | server/tests | 93 | Analysed |
| `server/tests/requests.rs` | server/tests | 88 | Analysed |
| `server/tests/retries.rs` | server/tests | 297 | Analysed |
| `server/tests/service.rs` | server/tests | 17 | Analysed |
| `server/tests/signature.rs` | server/tests | 181 | Analysed |
| `server/tests/tools.rs` | server/tests | 125 | Analysed |
| `server/tests/usage.rs` | server/tests | 71 | Analysed |
| `server/tests/validation.rs` | server/tests | 313 | Analysed |
| `server/tests/worker/agent.test.mjs` | server/tests | 210 | Analysed |
| `server/tests/worker/files.test.mjs` | server/tests | 39 | Analysed |
| `server/tests/worker/node-worker.mjs` | server/tests | 6 | Analysed |
| `server/tests/worker/probe.rs` | server/tests | 91 | Analysed |
| `server/tests/worker/support.mjs` | server/tests | 27 | Analysed |
| `server/tests/worker/task.test.mjs` | server/tests | 74 | Analysed |
| `server/tests/workflows.rs` | server/tests | 386 | Analysed |
| `shared/core/Cargo.toml` | shared/core | 31 | Analysed |
| `shared/core/src/accounts/application.rs` | shared/core | 414 | Analysed |
| `shared/core/src/accounts/keys.rs` | shared/core | 147 | Analysed |
| `shared/core/src/accounts/mod.rs` | shared/core | 30 | Analysed |
| `shared/core/src/accounts/nonces.rs` | shared/core | 72 | Analysed |
| `shared/core/src/accounts/password.rs` | shared/core | 296 | Analysed |
| `shared/core/src/accounts/rate.rs` | shared/core | 154 | Analysed |
| `shared/core/src/accounts/registry.rs` | shared/core | 312 | Analysed |
| `shared/core/src/accounts/sessions.rs` | shared/core | 187 | Analysed |
| `shared/core/src/accounts/tests.rs` | shared/core | 198 | Analysed |
| `shared/core/src/artifacts/batches.rs` | shared/core | 42 | Analysed |
| `shared/core/src/artifacts/files.rs` | shared/core | 175 | Analysed |
| `shared/core/src/artifacts/handover.rs` | shared/core | 93 | Analysed |
| `shared/core/src/artifacts/mod.rs` | shared/core | 10 | Analysed |
| `shared/core/src/artifacts/modules.rs` | shared/core | 113 | Analysed |
| `shared/core/src/artifacts/patch.rs` | shared/core | 395 | Analysed |
| `shared/core/src/folder.rs` | shared/core | 16 | Analysed |
| `shared/core/src/jobs/cleanup.rs` | shared/core | 115 | Analysed |
| `shared/core/src/jobs/excerpt.rs` | shared/core | 156 | Analysed |
| `shared/core/src/jobs/history.rs` | shared/core | 606 | Analysed |
| `shared/core/src/jobs/lease.rs` | shared/core | 329 | Analysed |
| `shared/core/src/jobs/live.rs` | shared/core | 97 | Analysed |
| `shared/core/src/jobs/mod.rs` | shared/core | 34 | Analysed |
| `shared/core/src/jobs/queue.rs` | shared/core | 223 | Analysed |
| `shared/core/src/jobs/record.rs` | shared/core | 75 | Analysed |
| `shared/core/src/jobs/settled.rs` | shared/core | 37 | Analysed |
| `shared/core/src/jobs/task.rs` | shared/core | 307 | Analysed |
| `shared/core/src/jobs/view.rs` | shared/core | 215 | Analysed |
| `shared/core/src/journal.rs` | shared/core | 209 | Analysed |
| `shared/core/src/lib.rs` | shared/core | 11 | Analysed |
| `shared/core/src/limits.rs` | shared/core | 187 | Analysed |
| `shared/core/src/nodes/installs.rs` | shared/core | 87 | Analysed |
| `shared/core/src/nodes/labels.rs` | shared/core | 89 | Analysed |
| `shared/core/src/nodes/machine.rs` | shared/core | 16 | Analysed |
| `shared/core/src/nodes/members.rs` | shared/core | 345 | Analysed |
| `shared/core/src/nodes/mod.rs` | shared/core | 31 | Analysed |
| `shared/core/src/nodes/placement.rs` | shared/core | 433 | Analysed |
| `shared/core/src/nodes/plan.rs` | shared/core | 158 | Analysed |
| `shared/core/src/nodes/portable.rs` | shared/core | 219 | Analysed |
| `shared/core/src/nodes/trust.rs` | shared/core | 114 | Analysed |
| `shared/core/src/nodes/usage.rs` | shared/core | 141 | Analysed |
| `shared/core/src/state/cluster.rs` | shared/core | 64 | Analysed |
| `shared/core/src/state/mod.rs` | shared/core | 82 | Analysed |
| `shared/core/src/state/release.rs` | shared/core | 33 | Analysed |
| `shared/core/src/state/request.rs` | shared/core | 24 | Analysed |
| `shared/core/src/state/restore.rs` | shared/core | 130 | Analysed |
| `shared/core/src/state/tests.rs` | shared/core | 313 | Analysed |
| `shared/core/src/translation/budget.rs` | shared/core | 53 | Analysed |
| `shared/core/src/translation/builtins.rs` | shared/core | 179 | Analysed |
| `shared/core/src/translation/detect.rs` | shared/core | 88 | Analysed |
| `shared/core/src/translation/expression/compare.rs` | shared/core | 48 | Analysed |
| `shared/core/src/translation/expression/evaluate.rs` | shared/core | 213 | Analysed |
| `shared/core/src/translation/expression/functions.rs` | shared/core | 143 | Analysed |
| `shared/core/src/translation/expression/mod.rs` | shared/core | 121 | Analysed |
| `shared/core/src/translation/expression/parse.rs` | shared/core | 237 | Analysed |
| `shared/core/src/translation/expression/template.rs` | shared/core | 75 | Analysed |
| `shared/core/src/translation/files.rs` | shared/core | 192 | Analysed |
| `shared/core/src/translation/github/composite.rs` | shared/core | 91 | Analysed |
| `shared/core/src/translation/github/condition.rs` | shared/core | 68 | Analysed |
| `shared/core/src/translation/github/container.rs` | shared/core | 74 | Analysed |
| `shared/core/src/translation/github/contexts.rs` | shared/core | 204 | Analysed |
| `shared/core/src/translation/github/docker.rs` | shared/core | 146 | Analysed |
| `shared/core/src/translation/github/files.rs` | shared/core | 57 | Analysed |
| `shared/core/src/translation/github/inputs.rs` | shared/core | 14 | Analysed |
| `shared/core/src/translation/github/javascript.rs` | shared/core | 72 | Analysed |
| `shared/core/src/translation/github/job.rs` | shared/core | 293 | Analysed |
| `shared/core/src/translation/github/jobs.rs` | shared/core | 225 | Analysed |
| `shared/core/src/translation/github/keys.rs` | shared/core | 23 | Analysed |
| `shared/core/src/translation/github/mod.rs` | shared/core | 119 | Analysed |
| `shared/core/src/translation/github/parameters.rs` | shared/core | 38 | Analysed |
| `shared/core/src/translation/github/reusable.rs` | shared/core | 124 | Analysed |
| `shared/core/src/translation/github/run.rs` | shared/core | 76 | Analysed |
| `shared/core/src/translation/github/steps.rs` | shared/core | 206 | Analysed |
| `shared/core/src/translation/github/translator.rs` | shared/core | 90 | Analysed |
| `shared/core/src/translation/github/types.rs` | shared/core | 155 | Analysed |
| `shared/core/src/translation/github/uses.rs` | shared/core | 231 | Analysed |
| `shared/core/src/translation/github/values.rs` | shared/core | 99 | Analysed |
| `shared/core/src/translation/github/variables.rs` | shared/core | 28 | Analysed |
| `shared/core/src/translation/groovy/expressions.rs` | shared/core | 262 | Analysed |
| `shared/core/src/translation/groovy/mod.rs` | shared/core | 15 | Analysed |
| `shared/core/src/translation/groovy/parser.rs` | shared/core | 137 | Analysed |
| `shared/core/src/translation/groovy/statements.rs` | shared/core | 263 | Analysed |
| `shared/core/src/translation/groovy/syntax.rs` | shared/core | 96 | Analysed |
| `shared/core/src/translation/groovy/tokens.rs` | shared/core | 268 | Analysed |
| `shared/core/src/translation/jenkins/agent.rs` | shared/core | 89 | Analysed |
| `shared/core/src/translation/jenkins/blocks.rs` | shared/core | 95 | Analysed |
| `shared/core/src/translation/jenkins/cells.rs` | shared/core | 135 | Analysed |
| `shared/core/src/translation/jenkins/commands.rs` | shared/core | 125 | Analysed |
| `shared/core/src/translation/jenkins/conditions.rs` | shared/core | 124 | Analysed |
| `shared/core/src/translation/jenkins/declarations.rs` | shared/core | 51 | Analysed |
| `shared/core/src/translation/jenkins/inline.rs` | shared/core | 144 | Analysed |
| `shared/core/src/translation/jenkins/jobs.rs` | shared/core | 158 | Analysed |
| `shared/core/src/translation/jenkins/mod.rs` | shared/core | 31 | Analysed |
| `shared/core/src/translation/jenkins/pipeline.rs` | shared/core | 95 | Analysed |
| `shared/core/src/translation/jenkins/sections.rs` | shared/core | 84 | Analysed |
| `shared/core/src/translation/jenkins/settings.rs` | shared/core | 94 | Analysed |
| `shared/core/src/translation/jenkins/stages.rs` | shared/core | 236 | Analysed |
| `shared/core/src/translation/jenkins/steps.rs` | shared/core | 145 | Analysed |
| `shared/core/src/translation/jenkins/syntax.rs` | shared/core | 50 | Analysed |
| `shared/core/src/translation/jenkins/translator.rs` | shared/core | 70 | Analysed |
| `shared/core/src/translation/jenkins/types.rs` | shared/core | 78 | Analysed |
| `shared/core/src/translation/jenkins/values.rs` | shared/core | 258 | Analysed |
| `shared/core/src/translation/json.rs` | shared/core | 430 | Analysed |
| `shared/core/src/translation/matrix.rs` | shared/core | 121 | Analysed |
| `shared/core/src/translation/mod.rs` | shared/core | 27 | Analysed |
| `shared/core/src/translation/plan.rs` | shared/core | 189 | Analysed |
| `shared/core/src/translation/prelude.sh` | shared/core | 481 | Analysed |
| `shared/core/src/translation/script.rs` | shared/core | 29 | Analysed |
| `shared/core/src/translation/shell.rs` | shared/core | 285 | Analysed |
| `shared/core/src/translation/submit.rs` | shared/core | 160 | Analysed |
| `shared/core/src/translation/synapse.rs` | shared/core | 444 | Analysed |
| `shared/core/src/translation/text.rs` | shared/core | 42 | Analysed |
| `shared/core/src/translation/unsupported.rs` | shared/core | 42 | Analysed |
| `shared/core/src/translation/yaml.rs` | shared/core | 269 | Analysed |
| `shared/core/src/workflows/advance.rs` | shared/core | 179 | Analysed |
| `shared/core/src/workflows/cleanup.rs` | shared/core | 43 | Analysed |
| `shared/core/src/workflows/create.rs` | shared/core | 178 | Analysed |
| `shared/core/src/workflows/mod.rs` | shared/core | 10 | Analysed |
| `shared/core/src/workflows/order.rs` | shared/core | 60 | Analysed |
| `shared/core/src/workflows/workflow.rs` | shared/core | 763 | Analysed |
| `shared/core/tests/execution.rs` | shared/core | 473 | Analysed |
| `shared/core/tests/fixtures/cases.json` | shared/core | 47 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/BurntSushi/ripgrep/.github/workflows/ci.yml` | shared/core | 291 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/SOURCES.txt` | shared/core | 22 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/apache/camel/Jenkinsfile` | shared/core | 246 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/apache/maven/Jenkinsfile` | shared/core | 79 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/apache/zookeeper/Jenkinsfile` | shared/core | 78 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/apache/zookeeper/Jenkinsfile-PreCommit` | shared/core | 62 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/actions/build-package/action.yml` | shared/core | 26 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/actions/setup-poetry/action.yml` | shared/core | 52 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/actions/verify-version/action.yml` | shared/core | 30 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/workflows/code-quality.yml` | shared/core | 49 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/workflows/python-publish-pypi.yml` | shared/core | 64 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/dotflow-io/dotflow/.github/workflows/test.yml` | shared/core | 42 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/expressjs/express/.github/workflows/ci.yml` | shared/core | 117 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/gin-gonic/gin/.github/workflows/gin.yml` | shared/core | 87 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/google/gson/.github/workflows/build.yml` | shared/core | 120 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/jenkins-docs/simple-java-maven-app/jenkins/Jenkinsfile` | shared/core | 30 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/jenkins-docs/simple-node-js-react-npm-app/jenkins/Jenkinsfile` | shared/core | 25 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/jenkins-docs/simple-python-pyinstaller-app/jenkins/Jenkinsfile` | shared/core | 33 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/pallets/click/.github/workflows/tests.yaml` | shared/core | 59 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/psf/requests/.github/workflows/run-tests.yml` | shared/core | 85 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/serde-rs/serde/.github/workflows/ci.yml` | shared/core | 162 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/snok/install-poetry/action.yml` | shared/core | 47 | Excluded |
| `shared/core/tests/fixtures/dashboard/pipelines/spf13/cobra/.github/workflows/test.yml` | shared/core | 130 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/actions/answer/action.yml` | shared/core | 20 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/actions/answer/main.js` | shared/core | 8 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/actions/answer/post.js` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/actions/greet/action.yml` | shared/core | 29 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/actions/greet/greet.sh` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/dashboard/repository/.github/workflows/ci.yml` | shared/core | 26 | Excluded |
| `shared/core/tests/fixtures/expected/actions-bare.json` | shared/core | 117 | Excluded |
| `shared/core/tests/fixtures/expected/actions-elsewhere.json` | shared/core | 117 | Excluded |
| `shared/core/tests/fixtures/expected/actions.json` | shared/core | 113 | Excluded |
| `shared/core/tests/fixtures/expected/broken.json` | shared/core | 14 | Excluded |
| `shared/core/tests/fixtures/expected/camel.json` | shared/core | 203 | Excluded |
| `shared/core/tests/fixtures/expected/click.json` | shared/core | 264 | Excluded |
| `shared/core/tests/fixtures/expected/cobra.json` | shared/core | 503 | Excluded |
| `shared/core/tests/fixtures/expected/containers.json` | shared/core | 135 | Excluded |
| `shared/core/tests/fixtures/expected/crlf.json` | shared/core | 35 | Excluded |
| `shared/core/tests/fixtures/expected/cycle.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/dotflow-publish.json` | shared/core | 270 | Excluded |
| `shared/core/tests/fixtures/expected/dotflow-quality.json` | shared/core | 115 | Excluded |
| `shared/core/tests/fixtures/expected/dotflow-test-bare.json` | shared/core | 116 | Excluded |
| `shared/core/tests/fixtures/expected/dotflow-test.json` | shared/core | 115 | Excluded |
| `shared/core/tests/fixtures/expected/duplicate.json` | shared/core | 14 | Excluded |
| `shared/core/tests/fixtures/expected/empty.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/express.json` | shared/core | 523 | Excluded |
| `shared/core/tests/fixtures/expected/formats.json` | shared/core | 286 | Excluded |
| `shared/core/tests/fixtures/expected/gin.json` | shared/core | 583 | Excluded |
| `shared/core/tests/fixtures/expected/gson.json` | shared/core | 286 | Excluded |
| `shared/core/tests/fixtures/expected/helpers.json` | shared/core | 1522 | Excluded |
| `shared/core/tests/fixtures/expected/jenkins-crlf.json` | shared/core | 37 | Excluded |
| `shared/core/tests/fixtures/expected/jenkins-sections-bare.json` | shared/core | 196 | Excluded |
| `shared/core/tests/fixtures/expected/jenkins-sections.json` | shared/core | 184 | Excluded |
| `shared/core/tests/fixtures/expected/jenkins-spread.json` | shared/core | 447 | Excluded |
| `shared/core/tests/fixtures/expected/jenkins-steps.json` | shared/core | 95 | Excluded |
| `shared/core/tests/fixtures/expected/jobs.json` | shared/core | 815 | Excluded |
| `shared/core/tests/fixtures/expected/maven.json` | shared/core | 63 | Excluded |
| `shared/core/tests/fixtures/expected/never.json` | shared/core | 31 | Excluded |
| `shared/core/tests/fixtures/expected/nojobs.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/repository.json` | shared/core | 40 | Excluded |
| `shared/core/tests/fixtures/expected/requests.json` | shared/core | 606 | Excluded |
| `shared/core/tests/fixtures/expected/ripgrep.json` | shared/core | 580 | Excluded |
| `shared/core/tests/fixtures/expected/serde.json` | shared/core | 306 | Excluded |
| `shared/core/tests/fixtures/expected/simple-java.json` | shared/core | 41 | Excluded |
| `shared/core/tests/fixtures/expected/simple-node.json` | shared/core | 33 | Excluded |
| `shared/core/tests/fixtures/expected/simple-python.json` | shared/core | 45 | Excluded |
| `shared/core/tests/fixtures/expected/snippets.json` | shared/core | 4862 | Excluded |
| `shared/core/tests/fixtures/expected/steps-bare.json` | shared/core | 367 | Excluded |
| `shared/core/tests/fixtures/expected/steps.json` | shared/core | 354 | Excluded |
| `shared/core/tests/fixtures/expected/textsteps.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/toomany.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/two.json` | shared/core | 14 | Excluded |
| `shared/core/tests/fixtures/expected/unknown.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/unreachable.json` | shared/core | 12 | Excluded |
| `shared/core/tests/fixtures/expected/yaml.json` | shared/core | 104 | Excluded |
| `shared/core/tests/fixtures/expected/zookeeper-precommit.json` | shared/core | 51 | Excluded |
| `shared/core/tests/fixtures/expected/zookeeper.json` | shared/core | 74 | Excluded |
| `shared/core/tests/fixtures/formats.json` | shared/core | 73 | Excluded |
| `shared/core/tests/fixtures/helpers.json` | shared/core | 36 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/app/.github/actions/image/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/app/.github/actions/local/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/app/.github/workflows/called.yml` | shared/core | 20 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/shared/.github/workflows/remote.yaml` | shared/core | 4 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/shared/.github/workflows/second.yaml` | shared/core | 6 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/broken/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/composite/action.yml` | shared/core | 28 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/docker-remote/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/docker/action.yml` | shared/core | 9 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/loop/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/nested/deep/action.yaml` | shared/core | 7 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/script/action.yml` | shared/core | 2 | Excluded |
| `shared/core/tests/fixtures/repositories/acme/tools/strange/action.yml` | shared/core | 1 | Excluded |
| `shared/core/tests/fixtures/snippets.json` | shared/core | 259 | Excluded |
| `shared/core/tests/fixtures/workflows/actions.yml` | shared/core | 36 | Excluded |
| `shared/core/tests/fixtures/workflows/broken.yml` | shared/core | 2 | Excluded |
| `shared/core/tests/fixtures/workflows/containers.yml` | shared/core | 17 | Excluded |
| `shared/core/tests/fixtures/workflows/crlf.jenkinsfile` | shared/core | 14 | Excluded |
| `shared/core/tests/fixtures/workflows/crlf.yml` | shared/core | 9 | Excluded |
| `shared/core/tests/fixtures/workflows/cycle.yml` | shared/core | 4 | Excluded |
| `shared/core/tests/fixtures/workflows/duplicate.yml` | shared/core | 5 | Excluded |
| `shared/core/tests/fixtures/workflows/empty.yml` | shared/core | 0 | Excluded |
| `shared/core/tests/fixtures/workflows/jobs.yml` | shared/core | 56 | Excluded |
| `shared/core/tests/fixtures/workflows/never.yml` | shared/core | 3 | Excluded |
| `shared/core/tests/fixtures/workflows/nojobs.yml` | shared/core | 2 | Excluded |
| `shared/core/tests/fixtures/workflows/sections.jenkinsfile` | shared/core | 101 | Excluded |
| `shared/core/tests/fixtures/workflows/spread.jenkinsfile` | shared/core | 46 | Excluded |
| `shared/core/tests/fixtures/workflows/steps.jenkinsfile` | shared/core | 78 | Excluded |
| `shared/core/tests/fixtures/workflows/steps.yml` | shared/core | 90 | Excluded |
| `shared/core/tests/fixtures/workflows/textsteps.yml` | shared/core | 2 | Excluded |
| `shared/core/tests/fixtures/workflows/toomany.yml` | shared/core | 3 | Excluded |
| `shared/core/tests/fixtures/workflows/two.yml` | shared/core | 3 | Excluded |
| `shared/core/tests/fixtures/workflows/unknown.yml` | shared/core | 3 | Excluded |
| `shared/core/tests/fixtures/workflows/unreachable.yml` | shared/core | 2 | Excluded |
| `shared/core/tests/fixtures/workflows/yaml.yml` | shared/core | 37 | Excluded |
| `shared/core/tests/generate.mjs` | shared/core | 94 | Analysed |
| `shared/core/tests/helpers.rs` | shared/core | 158 | Analysed |
| `shared/core/tests/jenkins.rs` | shared/core | 153 | Analysed |
| `shared/core/tests/limits.rs` | shared/core | 125 | Analysed |
| `shared/core/tests/plans.rs` | shared/core | 135 | Analysed |
| `shared/core/tests/support/mod.rs` | shared/core | 30 | Analysed |
| `shared/core/tests/support/shell.rs` | shared/core | 163 | Analysed |
| `shared/link/Cargo.toml` | shared/link | 24 | Analysed |
| `shared/link/build.rs` | shared/link | 9 | Analysed |
| `shared/link/proto/agent.proto` | shared/link | 115 | Analysed |
| `shared/link/src/client.rs` | shared/link | 321 | Analysed |
| `shared/link/src/lib.rs` | shared/link | 116 | Analysed |
| `shared/link/src/work.rs` | shared/link | 227 | Analysed |
| `shared/protocol/Cargo.toml` | shared/protocol | 16 | Analysed |
| `shared/protocol/src/application.rs` | shared/protocol | 101 | Analysed |
| `shared/protocol/src/cluster.rs` | shared/protocol | 151 | Analysed |
| `shared/protocol/src/identity.rs` | shared/protocol | 193 | Analysed |
| `shared/protocol/src/lib.rs` | shared/protocol | 984 | Analysed |
| `shared/protocol/src/node_limits.rs` | shared/protocol | 121 | Analysed |
| `shared/protocol/src/project.rs` | shared/protocol | 263 | Analysed |
| `shared/protocol/src/tools.rs` | shared/protocol | 155 | Analysed |
| `shared/protocol/src/translation.rs` | shared/protocol | 94 | Analysed |
| `shared/protocol/src/workflow.rs` | shared/protocol | 166 | Analysed |
| `shared/telemetry/Cargo.toml` | shared/telemetry | 13 | Analysed |
| `shared/telemetry/src/lib.rs` | shared/telemetry | 233 | Analysed |
| `shared/telemetry/src/transport.rs` | shared/telemetry | 67 | Analysed |
| `tests/e2e/run.py` | tests | 531 | Analysed |
