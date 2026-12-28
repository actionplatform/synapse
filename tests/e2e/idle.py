import collections
import glob
import os
import sys
import time

import run

SECONDS = 600
TOOLS = ["cargo", "cmake", "docker", "gcc", "git", "go", "java", "make", "mvn", "node", "php", "python3", "ruby"]


def shims(name):
    folder = os.path.join(run.WORK, f"shims-{name}")
    log = os.path.join(run.WORK, f"starts-{name}")
    os.makedirs(folder)
    open(log, "w").close()

    for tool in TOOLS:
        path = os.path.join(folder, tool)

        with open(path, "w") as file:
            file.write(f"#!/bin/sh\necho {tool} >> {log}\necho {tool} 1.0.0\n")

        os.chmod(path, 0o755)

    return folder, log


def switches(process):
    total = 0

    for path in glob.glob(f"/proc/{process.pid}/task/*/status"):
        total += sum(int(line.split()[1]) for line in run.read(path).splitlines() if line.startswith("voluntary_ctxt"))

    return total


def main(old):
    cluster = run.Cluster()
    new = run.BIN
    agents = {}

    for name, binary in [("before", old), ("after", new)]:
        folder, log = shims(name)
        run.BIN = binary
        process, _ = cluster.agent(name, "--device", name, env=dict(os.environ, PATH=f"{folder}:/usr/bin:/bin"))
        agents[name] = (process, log)

    time.sleep(30)

    first = {name: (switches(process), len(run.read(log).split())) for name, (process, log) in agents.items()}

    time.sleep(SECONDS)

    for name, (process, log) in agents.items():
        started = run.read(log).split()[first[name][1]:]
        print(name, "wake-ups", switches(process) - first[name][0], "starts", len(started), dict(collections.Counter(started)))

    for process in run.PROCESSES:
        run.stop(process)


main(sys.argv[1])
