import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.request

WINDOWS = os.name == "nt"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BIN = os.path.join(ROOT, "target", "release", "synapse.exe" if WINDOWS else "synapse")
WORK = tempfile.mkdtemp(prefix="synapse-e2e-")
PROCESSES = []
PASSWORD = "end-to-end-password"


def free_port():
    with socket.socket() as held:
        held.bind(("127.0.0.1", 0))

        return held.getsockname()[1]


def wait(what, check, seconds=90):
    end = time.time() + seconds

    while time.time() < end:
        found = check()

        if found:
            return found

        time.sleep(1)

    raise AssertionError(f"timed out waiting for {what}")


def run(arguments, timeout, check=False, **options):
    line = " ".join(arguments)

    with tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as out:
        try:
            done = subprocess.run(
                arguments, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT, timeout=timeout, **options,
            )
        except subprocess.TimeoutExpired:
            out.seek(0)

            raise AssertionError(f"{line} did not end in {timeout} seconds\n{out.read()[-4000:]}")

        out.seek(0)
        output = out.read()

    if check and done.returncode != 0:
        raise AssertionError(f"{line} ended with {done.returncode}\n{output[-4000:]}")

    return subprocess.CompletedProcess(arguments, done.returncode, output)


def start(name, arguments, **options):
    log = os.path.join(WORK, f"{name}.log")

    with open(log, "wb") as out:
        process = subprocess.Popen(arguments, stdout=out, stderr=subprocess.STDOUT, **options)

    PROCESSES.append(process)

    return process, log


def read(path):
    with open(path, encoding="utf-8", errors="replace") as file:
        return file.read()


class Cluster:
    def __init__(self):
        self.url = f"http://127.0.0.1:{free_port()}"
        address = self.url.split("//")[1]
        start("server", [BIN, "server", "--bind", address, "--state", os.path.join(WORK, "state.db")])
        wait("the server", lambda: self.answers(address))
        environment = dict(os.environ, SYNAPSE_PASSWORD=PASSWORD)
        line = [BIN, "token", "--server", self.url, "--email", "e2e@example.com"]
        shown = run(line, 60, check=True, env=environment).stdout
        self.admin = re.search(r"admin token\s+(\S+)", shown).group(1)
        self.join = re.search(r"join token\s+(\S+)", shown).group(1)

    def answers(self, address):
        host, port = address.split(":")

        with socket.socket() as held:
            return held.connect_ex((host, int(port))) == 0

    def cli(self, command, *arguments, timeout=300, check=True):
        line = [BIN, command, "--server", self.url, "--token", self.admin, *arguments]
        done = subprocess.run(line, capture_output=True, text=True, timeout=timeout, errors="replace")

        if check and done.returncode != 0:
            raise AssertionError(f"synapse {command} {' '.join(arguments)}\n{done.stdout}{done.stderr}")

        return done

    def request(self, method, path, body=None):
        request = urllib.request.Request(self.url + path, method=method, data=None if body is None else json.dumps(body).encode())
        request.add_header("Authorization", f"Bearer {self.admin}")
        request.add_header("Content-Type", "application/json")

        with urllib.request.urlopen(request, timeout=30) as answer:
            text = answer.read()

        return json.loads(text) if text else None

    def nodes(self):
        return self.request("GET", "/v1/nodes")

    def node(self, name):
        return next((node for node in self.nodes() if node["name"] == name), None)

    def agent(self, name, *arguments, url=None, **options):
        key = os.path.join(WORK, name, "node.key")
        process, log = start(name, [
            BIN, "agent", "--server", url or self.url, "--token", self.join, "--name", name, "--key-file", key, *arguments,
        ], **options)
        wait(f"the node {name}", lambda: self.node(name))

        return process, log


def stop(process):
    process.kill()
    process.wait()


def version_of(program, flag):
    found = shutil.which(program)

    if not found:
        return None

    done = run([found, flag], 120)

    if done.returncode != 0:
        return None

    match = re.search(r"\d+\.\d+[\d._]*", done.stdout)

    return match.group(0) if match else ""


def test_tools_are_detected(cluster):
    probes = {
        "cargo": (["cargo"], "--version"), "cmake": (["cmake"], "--version"), "dotnet": (["dotnet"], "--version"),
        "gcc": (["gcc"], "--version"), "git": (["git"], "--version"), "go": (["go"], "version"),
        "java": (["java"], "-version"), "make": (["make"], "--version"), "maven": (["mvn"], "--version"),
        "node": (["node"], "--version"), "php": (["php"], "--version"), "python": (["python3", "python"], "--version"),
        "ruby": (["ruby"], "--version"),
    }
    expected = {
        name for name, (programs, flag) in probes.items()
        if any(version_of(program, flag) is not None for program in programs)
    }

    def detected():
        return {tool["name"]: tool["version"] for tool in cluster.node("main").get("tools", [])}

    wait(f"the tools {sorted(expected)}", lambda: expected <= set(detected()))
    tools = detected()

    assert all(tools.values()), f"tools without a version: {tools}"
    print("    detected", tools)


def test_command_runs(cluster):
    done = cluster.cli("run", "--runs-on", "node:main", "echo", "hello from $(uname -s)")

    assert "hello from" in done.stdout, done.stdout


def test_work_goes_over_grpc(cluster):
    cluster.cli("run", "--runs-on", "node:main", "echo", "grpc")

    assert "work, logs and files go over gRPC" in read(os.path.join(WORK, "main.log"))


def workflow(cluster, name, text):
    path = os.path.join(WORK, f"{name}.yml")

    with open(path, "w", encoding="utf-8") as file:
        file.write(text)

    return cluster.cli("workflow", path)


def test_cache_stays_on_the_machine(cluster):
    workflow(cluster, "fill", """
jobs:
  fill:
    runs-on: node:main
    cache: e2e
    steps:
      - run: echo kept > "$SYNAPSE_CACHE/value"
""")
    workflow(cluster, "use", """
jobs:
  use:
    runs-on: node:main
    cache: e2e
    steps:
      - run: test "$(cat "$SYNAPSE_CACHE/value")" = kept
      - run: test -n "$PIP_CACHE_DIR" && test -n "$GOCACHE"
""")


def test_files_go_between_stages(cluster):
    workflow(cluster, "files", """
jobs:
  build:
    runs-on: node:main
    shards: 2
    artifacts: out/*.txt
    steps:
      - run: mkdir out && echo "part $SYNAPSE_SHARD" > "out/$SYNAPSE_SHARD.txt"
  check:
    runs-on: node:main
    needs: build
    files-from: build
    steps:
      - run: test "$(cat needs/build/1/out/1.txt)" = "part 1"
      - run: test "$(cat needs/build/2/out/2.txt)" = "part 2"
""")


def pending_until_cleared(cluster, key, limits, *arguments):
    cluster.request("PUT", f"/v1/nodes/{key}/limits", limits)
    line = [BIN, "run", "--server", cluster.url, "--token", cluster.admin, "--runs-on", "node:main", *arguments, "echo", "limited"]
    waiting = subprocess.Popen(line, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)

    try:
        wait("the held task", lambda: any(job["pending"] for job in cluster.request("GET", "/v1/jobs")), 30)
        time.sleep(3)
        assert waiting.poll() is None, f"{limits} did not hold the task: {waiting.communicate()[0]}"
        cluster.request("PUT", f"/v1/nodes/{key}/limits", {})
        output = waiting.communicate(timeout=90)[0]
        assert waiting.returncode == 0 and "limited" in output, output
    finally:
        waiting.kill()
        cluster.request("PUT", f"/v1/nodes/{key}/limits", {})


def test_device_limits_hold_tasks(cluster):
    key = cluster.node("main")["key"]
    minute = int(time.time() // 60 % 1440)

    try:
        cluster.request("PUT", f"/v1/nodes/{key}/limits", {"memory_mb": 64})
        refused = cluster.cli("run", "--runs-on", "node:main", "--memory-mb", "256", "echo", "big", check=False)
        assert refused.returncode != 0 and "no node of this cluster has the memory" in refused.stderr, refused.stderr
    finally:
        cluster.request("PUT", f"/v1/nodes/{key}/limits", {})

    cluster.cli("run", "--runs-on", "node:main", "--memory-mb", "256", "echo", "big")
    pending_until_cleared(cluster, key, {"hours": {"from": (minute + 120) % 1440, "to": (minute + 180) % 1440}})


def test_one_device_is_one_node(cluster):
    first, first_log = cluster.agent("twin")
    second_key = os.path.join(WORK, "again", "node.key")
    start("again", [BIN, "agent", "--server", cluster.url, "--token", cluster.join, "--name", "again", "--key-file", second_key])

    wait("the second agent", lambda: cluster.node("again"))
    wait("the first agent to end", lambda: first.poll() is not None)
    print("    the first agent stopped, as one device is one node:", read(first_log).strip().splitlines()[-1])

    names = sorted(node["name"] for node in cluster.nodes())
    assert "twin" not in names and "main" not in names, f"one machine shows as several nodes: {names}\n{read(first_log)}"


class Proxy:
    def __init__(self, target):
        self.target = ("127.0.0.1", int(target.rsplit(":", 1)[1]))
        self.blocks = True
        self.open = []
        self.listener = socket.socket()
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(64)
        self.url = f"http://127.0.0.1:{self.listener.getsockname()[1]}"
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            client, _ = self.listener.accept()
            threading.Thread(target=self.serve, args=(client,), daemon=True).start()

    def serve(self, client):
        try:
            first = client.recv(65536)
            http2 = first.startswith(b"PRI ")

            if not first or (http2 and self.blocks):
                client.close()
                return

            server = socket.create_connection(self.target)
            server.sendall(first)

            if http2:
                self.open.append((client, server))

            threading.Thread(target=self.copy, args=(server, client), daemon=True).start()
            self.copy(client, server)
        except OSError:
            client.close()

    def copy(self, source, sink):
        try:
            while data := source.recv(65536):
                sink.sendall(data)
        except OSError:
            pass

        for end in (source, sink):
            try:
                end.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

    def cut(self):
        self.blocks = True

        for client, server in self.open:
            for end in (client, server):
                try:
                    end.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass


def only_node(cluster, name, url):
    return cluster.agent(name, "--device", name, "--label", name, url=url)


def test_http_takes_over_when_grpc_is_blocked(cluster):
    proxy = Proxy(cluster.url)
    process, log = only_node(cluster, "blocked", proxy.url)

    try:
        done = cluster.cli("run", "--runs-on", "blocked", "echo", "over", "http", timeout=120)
        assert "over http" in done.stdout, done.stdout
        assert "work, logs and files go over HTTP" in read(log), read(log)
    finally:
        stop(process)


def test_http_takes_over_when_grpc_breaks(cluster):
    proxy = Proxy(cluster.url)
    proxy.blocks = False
    process, log = only_node(cluster, "broken", proxy.url)

    try:
        cluster.cli("run", "--runs-on", "broken", "echo", "first", timeout=120)
        wait("gRPC to work", lambda: "go over gRPC" in read(log))
        proxy.cut()
        done = cluster.cli("run", "--runs-on", "broken", "echo", "second", timeout=120)
        assert "second" in done.stdout, done.stdout
        assert "work, logs and files go over HTTP" in read(log), read(log)
    finally:
        stop(process)


def folder_of_its_own(name):
    folder = os.path.join(WORK, f"{name}-temporary")
    os.mkdir(folder)

    return folder, dict(os.environ, TMPDIR=folder, TMP=folder, TEMP=folder)


def test_a_stopped_agent_leaves_nothing(cluster):
    folder, environment = folder_of_its_own("leaving")
    group = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if WINDOWS else {}
    process, log = cluster.agent("leaving", "--device", "leaving", "--label", "leaving", env=environment, **group)
    beat = os.path.join(WORK, "beat")
    line = f"while :; do echo beat >> '{beat.replace(os.sep, '/')}'; sleep 1; done"
    known = {job["job_id"] for job in cluster.request("GET", "/v1/jobs")}
    waiting = subprocess.Popen([
        BIN, "run", "--server", cluster.url, "--token", cluster.admin, "--runs-on", "leaving", "--retries", "2", line,
    ])

    try:
        wait("the command to start", lambda: os.path.exists(beat))
        job = next(job["job_id"] for job in cluster.request("GET", "/v1/jobs") if job["job_id"] not in known)
        started = time.time()
        process.send_signal(signal.CTRL_BREAK_EVENT if WINDOWS else signal.SIGTERM)
        code = process.wait(timeout=20)
        wait("the task to go back to the queue", lambda: cluster.request("GET", f"/v1/jobs/{job}")["pending"] == 1, 20)
        assert time.time() - started < 25, "the task waited for its lease"
        assert code == 0, f"the agent ended with {code}\n{read(log)}"
        left = [name for name in os.listdir(folder) if name.startswith("synapse-agent-")]
        assert not left, left
        size = os.path.getsize(beat)
        time.sleep(3)
        assert os.path.getsize(beat) == size, "the command goes on"
    finally:
        waiting.kill()
        stop(process)


def test_the_files_of_a_task_stay_out_of_memory(cluster):
    if WINDOWS:
        return

    memory = tempfile.mkdtemp(prefix="synapse-e2e-", dir="/dev/shm")
    chosen = os.path.join(WORK, "chosen")
    line = 'pwd; echo "$TMPDIR"; df -P . "$TMPDIR" | grep -c tmpfs'

    try:
        for name, extra, parent in [
            ("beside", [], os.path.join(WORK, "beside", "work")),
            ("chosen", ["--work-dir", chosen], chosen),
        ]:
            process, _ = cluster.agent(
                name, "--device", name, "--label", name, *extra, env=dict(os.environ, TMPDIR=memory),
            )

            try:
                done = cluster.cli("run", "--runs-on", name, f"{line}; true")
                folder, scratch, in_memory = done.stdout.split()[-3:]
                assert folder.startswith(parent) and scratch.startswith(parent), done.stdout
                assert in_memory == "0", done.stdout
            finally:
                stop(process)
    finally:
        shutil.rmtree(memory)


def test_a_long_log_is_cut_and_not_held_in_memory(cluster):
    process, log = cluster.agent("talker", "--device", "talker", "--label", "talker")

    def peak():
        return int(re.search(r"VmHWM:\s+(\d+)", read(f"/proc/{process.pid}/status")).group(1)) // 1024

    try:
        cluster.cli("run", "--runs-on", "talker", "echo", "ready")
        before = 0 if WINDOWS else peak()
        line = "echo first; head -c 104857600 /dev/zero | tr '\\0' x; echo; echo last"
        done = cluster.cli("run", "--runs-on", "talker", line)
        assert "first" in done.stdout and "bytes left out" in done.stdout and "last" in done.stdout, done.stdout[:200]
        assert len(done.stdout) < 17 << 20, len(done.stdout)

        if not WINDOWS:
            print(f"    peak memory of the agent: {before} MB before, {peak()} MB after")
            assert peak() - before < 32, "the agent held the log in memory"
    finally:
        stop(process)


def docker_service(action):
    if WINDOWS:
        line = "Stop-Service docker -Force" if action == "stop" else "Start-Service docker"
        print(run(["powershell", "-NoProfile", "-Command", line], 120, check=True).stdout, end="")
    else:
        print(run(["sudo", "timeout", "--kill-after=10", "90", "systemctl", action, "docker.socket", "docker"], 120, check=True).stdout, end="")


def docker_answers():
    try:
        return run(["docker", "version"], 30).returncode == 0
    except AssertionError as hung:
        print("   ", hung)

        return False


def test_docker_is_followed(cluster):
    labels = lambda: cluster.node("main")["labels"]

    docker_service("start")
    wait("Docker to answer", docker_answers, 120)
    wait("the docker label", lambda: "docker" in labels(), 120)

    try:
        docker_service("stop")
        wait("the docker label to go", lambda: "docker" not in labels(), 90)
    finally:
        docker_service("start")

    wait("the docker label to come back", lambda: "docker" in labels(), 120)


def test_command_runs_in_a_container(cluster):
    if WINDOWS:
        print("    skipped: the engine of this runner runs Windows containers only")
        return

    done = cluster.cli(
        "run", "--runs-on", "node:main", "--image", "alpine:3", "cat /etc/os-release && echo cached > /cache/x || true",
    )
    assert "Alpine" in done.stdout, done.stdout

    workflow(cluster, "container", """
jobs:
  make:
    runs-on: node:main
    image: alpine:3
    cache: box
    artifacts: made.txt
    steps:
      - run: echo made > made.txt && echo kept > "$SYNAPSE_CACHE/value"
  read:
    runs-on: node:main
    image: alpine:3
    cache: box
    needs: make
    files-from: make
    steps:
      - run: test "$(cat needs/make/1/made.txt)" = made && test "$(cat /cache/value)" = kept
""")


def test_files_of_a_container_are_deleted(cluster):
    if WINDOWS:
        return

    folder, environment = folder_of_its_own("boxes")
    process, log = cluster.agent("boxes", "--device", "boxes", "--label", "boxes", env=environment)
    tasks = lambda: [path for agent in os.scandir(folder) for path in os.listdir(agent.path) if re.fullmatch(r"\d+-\d+", path)]

    try:
        assert os.getuid() != 0, "this test needs a user who is not root"
        cluster.cli("run", "--runs-on", "boxes", "--image", "alpine:3", "mkdir -p a/b && touch a/b/c && chmod 700 a && id -u && ls -lnR")
        wait("the files of the container to go", lambda: not tasks(), 60)
        assert "files stay" not in read(log), read(log)
    finally:
        stop(process)


def install(cluster, name, tool):
    key = cluster.node(name)["key"]
    print(f"    tools before installing {tool}:", cluster.node(name).get("tools"))

    try:
        done = cluster.cli("install", key, tool, timeout=480, check=False)
    except subprocess.TimeoutExpired:
        for told in cluster.node(name).get("installs", []):
            print(f"    install of {told['tool']}, {told['state']}:", told.get("log", "")[-4000:])

        raise AssertionError(f"install of {tool} did not end in 8 minutes")

    print(done.stdout[-4000:], done.stderr)
    assert done.returncode == 0, f"install of {tool} failed"

    if WINDOWS:
        print(run(["cmd", "/c", "where python python3 ruby go"], 60).stdout)

    try:
        wait(f"{tool} to be detected", lambda: tool in [found["name"] for found in cluster.node(name).get("tools", [])], 110)
    finally:
        print(f"    tools after installing {tool}:", cluster.node(name).get("tools"))


def test_linux_installs_tools(cluster):
    if WINDOWS:
        return

    name = "clean"
    print(run([
        "docker", "run", "--detach", "--name", "synapse-e2e-clean", "--network", "host", "--volume", f"{BIN}:/usr/bin/synapse:ro",
        "ubuntu:24.04", "synapse", "agent", "--server", cluster.url, "--token", cluster.join, "--name", name,
    ], 300, check=True).stdout)

    try:
        wait("the node in a clean system", lambda: cluster.node(name))
        assert not cluster.node(name).get("tools"), cluster.node(name)["tools"]
        assert cluster.node(name)["remote_install"]

        for tool in ["git", "go", "python"]:
            install(cluster, name, tool)

        cluster.cli("run", "--runs-on", f"node:{name}", "--requires", "go", "go version && git --version && python3 -V")
    finally:
        try:
            print(run(["docker", "logs", "synapse-e2e-clean"], 60).stdout)
        finally:
            run(["docker", "rm", "--force", "synapse-e2e-clean"], 120)


def test_windows_installs_tools(cluster):
    if not WINDOWS:
        return

    assert cluster.node("main")["remote_install"]

    failed = []

    for tool in ["python", "ruby", "go"]:
        try:
            install(cluster, "main", tool)
        except AssertionError:
            traceback.print_exc()
            failed.append(tool)

    assert not failed, f"not installed and detected: {failed}"


def catalog_file():
    for folder, inside, files in os.walk(ROOT):
        inside[:] = [name for name in inside if name not in {"target", ".git", "node_modules"}]

        if "tools.rs" in files and "pub const CATALOG" in read(os.path.join(folder, "tools.rs")):
            return os.path.join(folder, "tools.rs")

    raise AssertionError("no catalog of tools in the repository")


def test_catalog_packages_exist(cluster):
    catalog = read(catalog_file())
    missing = []

    if WINDOWS:
        for package in re.findall(r'(?:machine|user)\("([^"]+)"\)', catalog):
            found = run(
                ["winget", "show", "--id", package, "--exact", "--source", "winget", "--accept-source-agreements", "--disable-interactivity"],
                120,
            )

            if found.returncode != 0:
                missing.append(package)
    else:
        update = [
            "sudo", "timeout", "--kill-after=10", "150", "apt-get", "update", "-qq",
            "-o", "Acquire::http::Timeout=20", "-o", "Acquire::https::Timeout=20", "-o", "Acquire::Retries=1",
        ]
        print(run(update, 180, check=True).stdout, end="")

        for package in re.findall(r'Some\("([a-z0-9.+-]+)"\)\),', catalog):
            if run(["apt-cache", "show", package], 60).returncode != 0:
                missing.append(package)

    assert not missing, f"no such package: {missing}"


def main():
    cluster = Cluster()
    cluster.agent("main")
    wanted = sys.argv[1:]
    tests = [(name, test) for name, test in globals().items() if name.startswith("test_")]
    tests.sort(key=lambda pair: pair[0] == "test_one_device_is_one_node")
    failed = []

    for name, test in tests:
        if wanted and name not in wanted:
            continue

        print(f"::group::{name}", flush=True)
        started = time.time()

        try:
            test(cluster)
            result = "passed"
        except Exception:
            traceback.print_exc()
            failed.append(name)
            result = "FAILED"

        print("::endgroup::")
        print(f"{result}: {name} ({time.time() - started:.0f}s)", flush=True)

    for process in PROCESSES:
        stop(process)

    if failed:
        for log in ["server.log", "main.log"]:
            print(f"::group::{log}")
            print(read(os.path.join(WORK, log))[-20000:])
            print("::endgroup::")

        sys.exit(f"failed: {', '.join(failed)}")

    shutil.rmtree(WORK, ignore_errors=True)


if __name__ == "__main__":
    main()
