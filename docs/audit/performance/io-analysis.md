# Disk I/O analysis: client side

Scope: programs that run on user machines (agent, CLI, runtime, desktop, link, protocol, telemetry, Python SDK). Full findings with code, fix and validation: [findings.md](findings.md).

Evidence words: **proven by code**, **calculated** from constants in the source, **measured** on one busy development machine, **needs a benchmark**.

## Findings

| Id | Severity | Finding | Now | After |
|---|---|---|---|---|
| CLI-001 | P1 | The command-line agent leaves its work folder and commands behind on Ctrl-C or SIGTERM | Time O(1) at exit; disk O(restarts x (project cache + open task folders)), with the project cache up to 2 GiB each | Time O(size of the work folder) at exit; disk O(1) folders |
| CLI-002 | P1 | Files made by a container can stay on disk, and nobody is told | Disk O(tasks run in containers), without limit in the failing case; the cache limit does not see the trash | Disk O(running tasks + cache limit) |
| CLI-016 | P2 | Every task reads, hashes and writes the whole project again | O(project bytes) read, hashed and written per task, plus O(F log F) for the trim | O(files) clone calls on file systems with copy-on-write; O(bytes) kernel copy elsewhere |
| CLI-030 | P3 | The output of a container is written to disk twice | Disk O(2 x output), with JSON on top | Disk O(output) |
| CLI-034 | P3 | A slot deletes the task folder before it asks for more work | O(files) between two tasks | O(1): rename, then delete in another thread |
| CLI-037 | P3 | The desktop deletes the old work folder before it shows a window | O(files left by the last run) before the window | O(1): one rename |
| CLI-045 | P4 | The follower opens the log file again each second | O(1) open per second per command | O(1) read |
| CLI-048 | P4 | The end-to-end test leaves its folder and waits fixed times | 30 s and one folder per run | Time of the event; no folder |

## What the client writes

| Data | Place | Limit | Removed when |
|---|---|---|---|
| Task folder (inputs, outputs, project) | `<temp>/synapse-agent-<pid>-<n>/` | none | the task ends; errors are ignored |
| Command log | task folder | none | with the task folder |
| Project cache | `files/` in the same folder | 2 GiB | a normal end only |
| Dependency caches | cache folder of the user | 20 GiB per cluster id | trim, at most once per hour |
| Trash of the caches | in the cache folder | not counted | each trim; errors are ignored |
| Docker log | folder of Docker | set by Docker | with the container |
| Desktop work folder | data folder of the application | none | next start |

Measured on one development machine: 133 folders of old agents with 1,686,652 KB in the temporary folder. Folders of test runs are included.

## Disk work of one project task

For a project of B bytes and F files, with everything in the cache (proven by code):

1. read B bytes from the cache;
2. hash B bytes;
3. write B bytes to the task folder;
4. list the cache folder and sort it, O(F log F);
5. delete F files at the end, in the slot.

New files add one more write and one more hash. A clone copy (APFS, Btrfs, XFS) removes most of steps 1 to 3 (CLI-016).

## Flush

The only explicit flush in the client is `sync_all` for the settings of the desktop, which change seldom. Work folders do not need one, and a project file is checked by its hash when it is read.

## Order of work

1. Clean up on signals and at the start (CLI-001).
2. Report folders that cannot be deleted, and count the trash (CLI-002).
3. Copy in the kernel (CLI-016).
4. Delete outside the slot (CLI-034, CLI-037).

## Benchmarks that are missing

- `prepare` for 100 and 5,000 files, cold and warm, on APFS, ext4 and NTFS.
- Trim of a cache with 200,000 files.
- Files made by root in a container on Linux with rootful Docker (a reproduction, not a benchmark).
