"""Changes the servers of one PostgreSQL under load: from the released version to two servers, a kill, a rolling update and back."""

import http.client
import json
import os
import re
import select
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
NEW = os.path.join(ROOT, "target", "release", "synapse")
OLD = os.environ["SYNAPSE_OLD_BINARY"]
DATABASE = os.environ["DATABASE_URL"]
WORK = tempfile.mkdtemp(prefix="synapse-servers-")
LEDGER = os.path.join(WORK, "ledger")
CLUSTERS = 6
AGENTS = 2
PASSWORD = "end-to-end-password"
FAILURES = (OSError, http.client.HTTPException, urllib.error.URLError, json.JSONDecodeError)


def wait(what, check, seconds=120):
    end = time.time() + seconds

    while time.time() < end:
        found = check()

        if found:
            return found

        time.sleep(0.5)

    raise AssertionError(f"timed out waiting for {what}")


def free_port():
    with socket.socket() as held:
        held.bind(("127.0.0.1", 0))

        return held.getsockname()[1]


def start(name, arguments, **variables):
    log = open(os.path.join(WORK, f"{name}.log"), "ab")
    environment = dict(os.environ, HOME=os.path.join(WORK, name), **variables)

    os.makedirs(environment["HOME"], exist_ok=True)

    return subprocess.Popen(arguments, stdout=log, stderr=subprocess.STDOUT, env=environment)


class Server:
    def __init__(self, name, binary, shared):
        self.name = name
        self.port = free_port()
        address = f"127.0.0.1:{self.port}"
        extra = ["--peer-address", f"http://{address}"] if shared else []
        limits = {"SYNAPSE_MAX_CLUSTER_JOBS": "10000", "SYNAPSE_MAX_CLUSTER_TASKS": "100000"}
        self.process = start(name, [binary, "server", "--bind", address, *extra], **limits)

    def ready(self):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{self.port}/ready", timeout=3) as answer:
                return answer.status == 200
        except FAILURES:
            return False

    def stop(self):
        self.process.send_signal(signal.SIGTERM)
        self.process.wait(timeout=30)

    def kill(self):
        self.process.kill()
        self.process.wait()


class Balancer:
    """Sends each connection to a server that is ready, as a proxy with a health check does."""

    def __init__(self):
        self.servers = []
        self.ready = []
        self.turn = 0
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.url = f"http://127.0.0.1:{self.listener.getsockname()[1]}"
        threading.Thread(target=self.watch, daemon=True).start()
        threading.Thread(target=self.accept, daemon=True).start()

    def watch(self):
        while True:
            self.ready = [server for server in list(self.servers) if server.ready()]
            time.sleep(0.3)

    def accept(self):
        while True:
            client, _ = self.listener.accept()
            threading.Thread(target=self.serve, args=(client,), daemon=True).start()

    def serve(self, client):
        for _ in range(100):
            ready = self.ready

            if ready:
                self.turn += 1

                try:
                    server = socket.create_connection(("127.0.0.1", ready[self.turn % len(ready)].port), timeout=2)
                    server.settimeout(None)
                    break
                except OSError:
                    pass

            time.sleep(0.1)
        else:
            client.close()

            return

        pairs = {client: server, server: client}

        try:
            while True:
                for source in select.select(list(pairs), [], [])[0]:
                    data = source.recv(65536)

                    if not data:
                        return

                    pairs[source].sendall(data)
        except OSError:
            pass
        finally:
            client.close()
            server.close()


class Cluster:
    def __init__(self, url, number):
        self.url = url
        self.number = number
        line = [OLD, "token", "--server", url, "--email", f"owner{number}@example.com"]
        environment = dict(os.environ, SYNAPSE_PASSWORD=PASSWORD)
        shown = subprocess.run(line, env=environment, capture_output=True, text=True, timeout=60, check=True).stdout
        self.admin = re.search(r"admin token\s+(\S+)", shown).group(1)
        self.join = re.search(r"join token\s+(\S+)", shown).group(1)
        self.sent = []

    def request(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.url + path, method=method, data=data)
        request.add_header("Authorization", f"Bearer {self.admin}")
        request.add_header("Content-Type", "application/json")

        with urllib.request.urlopen(request, timeout=40) as answer:
            text = answer.read()

        return json.loads(text) if text else None

    def insist(self, method, path, body=None, seconds=90):
        end = time.time() + seconds

        while True:
            try:
                return self.request(method, path, body)
            except FAILURES as error:
                told = error.read().decode() if isinstance(error, urllib.error.HTTPError) else error

                if time.time() >= end or (isinstance(error, urllib.error.HTTPError) and error.code in (400, 401, 403, 404, 422)):
                    raise AssertionError(f"{method} {path}: {error} {told}")

                time.sleep(0.5)

    def submit(self, job):
        limits = {"memory_mb": 16, "fuel": 0, "timeout_secs": 60}
        name = f"{self.number}-{job}"
        tasks = [
            {
                "job_id": job, "module_sha": "", "args": [], "input_names": [], "limits": limits,
                "command": f"echo {name}-{number} >> {LEDGER}; sleep 0.2",
            }
            for number in range(3)
        ]

        self.insist("POST", "/v1/jobs", {"request_key": job, "tasks": tasks})
        self.sent.append(job)


class Load:
    """Submits jobs to every cluster until it is told to stop."""

    def __init__(self, clusters):
        self.clusters = clusters
        self.over = False
        self.errors = []
        self.threads = [threading.Thread(target=self.run, args=(cluster,), daemon=True) for cluster in clusters]

        for thread in self.threads:
            thread.start()

    def run(self, cluster):
        try:
            while not self.over:
                cluster.submit(f"job-{len(cluster.sent)}")
                time.sleep(1)
        except Exception as error:
            self.errors.append(error)

    def check(self):
        if self.errors:
            raise self.errors[0]

    def end(self):
        self.over = True

        for thread in self.threads:
            thread.join(120)

        self.check()


def lines():
    if not os.path.exists(LEDGER):
        return []

    with open(LEDGER, encoding="utf-8") as file:
        return file.read().split()


def goes_on(load, what, seconds=60):
    """Waits until every cluster ran more tasks than when this was called."""
    before = len(lines())
    ended = {cluster.number: sum(line.startswith(f"{cluster.number}-") for line in lines()) for cluster in load.clusters}
    started = time.time()

    def more():
        load.check()

        return all(sum(line.startswith(f"{number}-") for line in lines()) >= count + 6 for number, count in ended.items())

    wait(f"work after {what}", more, seconds)
    print(f"{what}: every cluster works after {time.time() - started:.0f}s, {len(lines()) - before} tasks started", flush=True)


def unfinished(clusters):
    return [
        (cluster.number, job)
        for cluster in clusters
        for job in cluster.sent
        if cluster.insist("GET", f"/v1/jobs/{job}")["done"] != 3
    ]


def main():
    balancer = Balancer()
    released = Server("released", OLD, False)
    balancer.servers.append(released)
    wait("the released version", released.ready)

    clusters = [Cluster(balancer.url, number) for number in range(CLUSTERS)]
    agents = []

    for cluster in clusters:
        for number in range(AGENTS):
            name = f"agent-{cluster.number}-{number}"
            line = [OLD, "agent", "--server", balancer.url, "--token", cluster.join, "--name", name]
            agents.append(start(name, [*line, "--key-file", os.path.join(WORK, f"{name}.key")]))

        wait("the agents", lambda: len(cluster.request("GET", "/v1/nodes")) == AGENTS)

    load = Load(clusters)
    goes_on(load, "the released version alone")

    first = Server("first", NEW, True)
    balancer.servers.append(first)
    time.sleep(3)

    assert released.ready() and not first.ready(), "two servers used the state although one of them runs alone"

    released.stop()
    goes_on(load, "the update to a server that shares the state")

    second = Server("second", NEW, True)
    balancer.servers.append(second)
    wait("the second server", second.ready)
    goes_on(load, "a second server")
    time.sleep(20)

    first.kill()
    goes_on(load, "a killed server", 90)

    third = Server("third", NEW, True)
    balancer.servers.append(third)
    wait("the third server", third.ready)
    second.stop()
    goes_on(load, "a rolling update")

    back = Server("back", OLD, False)
    balancer.servers.append(back)
    time.sleep(3)

    assert third.ready() and not back.ready(), "the released version used the state beside another server"

    third.stop()
    goes_on(load, "the return to the released version", 90)
    load.end()

    wait("the end of every job", lambda: not unfinished(clusters), 180)

    ran = lines()
    expected = {f"{cluster.number}-{job}-{number}" for cluster in clusters for job in cluster.sent for number in range(3)}
    repeated = sorted({line for line in ran if ran.count(line) > 1})

    assert set(ran) == expected, f"lost: {sorted(expected - set(ran))[:10]}, unknown: {sorted(set(ran) - expected)[:10]}"
    assert not repeated, f"tasks that ran more than once: {repeated[:10]}"
    print(f"{len(ran)} tasks of {CLUSTERS} clusters ran once each")

    for agent in agents:
        agent.kill()

    back.stop()


if __name__ == "__main__":
    try:
        main()
    except BaseException:
        for name in sorted(os.listdir(WORK)):
            if name.endswith(".log"):
                with open(os.path.join(WORK, name), encoding="utf-8", errors="replace") as file:
                    print(f"::group::{name}\n{file.read()[-12000:]}\n::endgroup::")

        sys.stdout.flush()
        raise
