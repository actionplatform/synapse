import hashlib
import json
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest import mock
from urllib.parse import parse_qs, urlsplit

from synapse import Cluster

MODULE = b"\0asm" + b"m" * 4096


class Server:
    """Keeps tasks in memory. Each listing of a job ends the next `step` of them."""

    def __init__(self):
        self.tasks = {}
        self.modules = set()
        self.requests = []
        self.listed = 0
        self.now = 1
        self.step = 1
        self.drop_ready = False

    def listing(self, job_id, since):
        self.now += 1
        of_job = [task for task in self.tasks.values() if task["job_id"] == job_id]

        for task in [task for task in of_job if task["status"] == "pending"][: self.step]:
            task.update(status="done", ended=self.now)

        counts = {name: sum(task["status"] == name for task in of_job) for name in ("staging", "pending", "done")}
        shown = of_job

        if since is not None:
            shown = [task for task in of_job if task.get("ended", -1) >= since]

        answer = {**counts, "running": 0, "failed": 0, "total": len(of_job), "tasks": [record(task) for task in shown]}

        if since is not None:
            answer["now"] = self.now + 1

        return answer


def record(task):
    return {
        "task_id": task["task_id"],
        "status": task["status"],
        "outcome": "Completed",
        "outputs": [],
        "agent": "a",
        "elapsed_ms": 1,
        "attempts": 1,
    }


class Answering(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True

    def do_GET(self):
        state = self.server.state
        url = urlsplit(self.path)
        parts = url.path.split("/")
        state.requests.append(f"GET {parts[2]}")

        if parts[2] == "jobs":
            since = parse_qs(url.query).get("since")
            body = json.dumps(state.listing(parts[3], int(since[0]) if since else None)).encode()
            state.listed += len(body)
            self._answer(200, body)

        else:
            self._answer(200, json.dumps(record(state.tasks[int(parts[-1])])).encode())

    def do_PUT(self):
        state = self.server.state
        body = self.rfile.read(int(self.headers["Content-Length"]))

        if self.path != "/v1/modules":
            state.requests.append("PUT inputs")
            self._answer(200, b"")

            return

        state.requests.append("PUT modules")
        sha = hashlib.sha256(body).hexdigest()
        state.modules.add(sha)
        self._answer(200, json.dumps({"sha": sha}).encode())

    def do_POST(self):
        state = self.server.state
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        parts = self.path.split("/")

        if len(parts) == 3:
            self._create(json.loads(body))

            return

        state.requests.append("POST ready")
        task = state.tasks[int(parts[3])]

        if task["status"] != "staging":
            self._answer(409, b"the task was already sent")

            return

        task["status"] = "pending"

        if state.drop_ready:
            state.drop_ready = False
            self.close_connection = True

            return

        self._answer(200, b"")

    def _create(self, spec):
        state = self.server.state
        state.requests.append("POST tasks")

        if spec["command"] is None and spec["module_sha"] not in state.modules:
            self._answer(422, b"the module was not uploaded")

            return

        task_id = len(state.tasks) + 1
        state.tasks[task_id] = {
            "task_id": task_id,
            "job_id": spec["job_id"],
            "status": "staging",
            "key": spec["request_key"],
        }
        self._answer(200, json.dumps({"task_id": task_id}).encode())

    def _answer(self, status, body):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class PollTest(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Answering)
        self.server.daemon_threads = True
        self.server.state = self.state = Server()
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.cluster = Cluster(f"http://127.0.0.1:{self.server.server_port}", "t" * 40, poll_interval=0.001)

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def listed_bytes(self, tasks, step):
        job = self.cluster.map_run("true", [{}] * tasks, check=False)
        self.state.step = step
        self.state.listed = 0

        self.assertEqual(len(job.gather(timeout=60)), tasks)

        return self.state.listed

    def test_the_bytes_of_a_map_do_not_grow_with_the_polls(self):
        few_polls = self.listed_bytes(2000, step=500)
        many_polls = self.listed_bytes(2000, step=20)

        self.assertLess(many_polls, few_polls * 1.2)
        self.assertLess(many_polls, 2000 * 200)

    def test_a_future_read_while_iterating_is_not_given_an_old_answer(self):
        job = self.cluster.map_run("true", [{}] * 3, check=False, retries=1)
        self.state.step = 3
        first, second, third = job
        seen = []

        for future in job.as_completed(timeout=5):
            seen.append(future.result().task_id)
            third.done()

        self.assertEqual(sorted(seen), [first.task_id, second.task_id, third.task_id])

    def test_one_task_is_read_alone(self):
        future = self.cluster.run("true", check=False)
        self.state.tasks[future.task_id]["status"] = "done"

        future.result(timeout=5)

        self.assertIn("GET history", self.state.requests)
        self.assertNotIn("GET jobs", self.state.requests)

    def test_sends_a_module_once_and_again_when_the_server_dropped_it(self):
        for index in range(3):
            self.cluster.submit(MODULE, ("a", b"%d" % index), pure=False, check=False)

        self.assertEqual(self.state.requests.count("PUT modules"), 1)

        self.state.modules.clear()
        self.cluster.submit(MODULE, pure=False, check=False)

        self.assertEqual(self.state.requests.count("PUT modules"), 2)

    def test_repeats_ready_after_a_lost_answer(self):
        self.cluster.run("true", check=False)
        self.state.drop_ready = True

        with mock.patch("synapse.transport.time.sleep"):
            self.cluster.run("true", check=False)

        self.assertEqual(self.state.requests.count("POST ready"), 3)
        self.assertEqual(len(self.state.tasks), 2)

    def test_forgets_results_above_the_byte_limit(self):
        with mock.patch("synapse.cluster.REMEMBERED_BYTES", 10):
            for name in ("first", "second"):
                future = self.cluster.run(name, pure=True, check=False)
                future._result = mock.Mock(outputs={"a": b"123456789"})

            self.cluster.trim()

        self.assertEqual([future.task_id for future in self.cluster._sent.values()], [2])


if __name__ == "__main__":
    unittest.main()
