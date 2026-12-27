"""Runs against a real server and agent. Set SYNAPSE_BIN to the `synapse` binary."""

import os
import re
import socket
import struct
import subprocess
import tempfile
import time
import unittest
import zlib
from unittest import mock

from synapse import Cluster, ResultTimeout, ServerError, TaskFailed, Unschedulable

BINARY = os.environ.get("SYNAPSE_BIN")
RESIZE = os.environ.get("SYNAPSE_TEST_RESIZE")


def module(body):
    code = bytes([1, len(body)]) + body

    return (
        b"\0asm\x01\0\0\0"
        b"\x01\x04\x01\x60\x00\x00"
        b"\x03\x02\x01\x00"
        b"\x05\x03\x01\x00\x01"
        b"\x07\x13\x02\x06memory\x02\x00\x06_start\x00\x00" + bytes([10, len(code)]) + code
    )


EMPTY = module(b"\x00\x0b")
TRAP = module(b"\x00\x00\x0b")


def png(width, height):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(b"\0" + bytes([row % 256, 90, 180]) * width for row in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)

    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))

        return probe.getsockname()[1]


def listening(port):
    with socket.socket() as probe:
        return probe.connect_ex(("127.0.0.1", port)) == 0


def until(check, seconds=30):
    deadline = time.monotonic() + seconds

    while time.monotonic() < deadline:
        try:
            if check():
                return

        except ServerError as error:
            if error.status is not None:
                raise

        time.sleep(0.1)

    raise AssertionError("timed out")


@unittest.skipUnless(BINARY, "set SYNAPSE_BIN to run against a real server")
class ServerTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory()
        cls.processes = []
        cls.addClassCleanup(cls.stop)
        cls.url = f"http://127.0.0.1:{free_port()}"
        cls.start("server", "--bind", cls.url.split("//")[1])
        cls.token = cls.create_cluster()
        cls.agent("main")

    @classmethod
    def stop(cls):
        for process in cls.processes:
            process.kill()
            process.wait()

        cls.directory.cleanup()

    @classmethod
    def create_cluster(cls):
        until(lambda: listening(int(cls.url.rsplit(":")[-1])))

        shown = subprocess.check_output(
            [BINARY, "token", "--server", cls.url, "--email", "sdk@example.com"],
            env={**os.environ, "SYNAPSE_PASSWORD": "a password for tests"},
            text=True,
        )

        return re.search(r"syn_admin_[0-9a-f]+", shown)[0]

    @classmethod
    def start(cls, *args):
        environment = {name: value for name, value in os.environ.items() if name != "DATABASE_URL"}
        environment["SYNAPSE_STATE"] = "memory"
        process = subprocess.Popen(
            [BINARY, *args], env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        )
        cls.processes.append(process)

        return process

    @classmethod
    def agent(cls, name):
        process = cls.start(
            "agent",
            "--server", cls.url,
            "--token", cls.token,
            "--name", name,
            "--label", name,
            "--concurrency", "2",
            "--key-file", os.path.join(cls.directory.name, f"{name}.key"),
            "--device", name,
        )
        until(lambda: any(node["name"] == name for node in cls.client().nodes()))

        return process

    @classmethod
    def client(cls):
        return Cluster(cls.url, cls.token, poll_interval=0.2)

    def setUp(self):
        self.cluster = self.client()

    def test_submit_runs_a_module(self):
        result = self.cluster.submit(EMPTY, ("data.txt", b"submit"), memory="64MB").result(timeout=60)

        self.assertEqual(result.outcome, "Completed")

    def test_map_returns_results_in_order_and_sends_equal_inputs_once(self):
        job = self.cluster.map(EMPTY, [("a", b"1"), ("a", b"2"), ("a", b"1")])

        self.assertEqual(len(list(job.as_completed(timeout=60))), 3)
        self.assertEqual(len(job.gather(timeout=60)), 3)
        self.assertIs(job[0], job[2])
        self.assertNotEqual(job[0].task_id, job[1].task_id)

    def test_equal_submissions_share_a_task_across_clients(self):
        first = self.cluster.submit(EMPTY, ("a", b"shared"))
        first.result(timeout=60)

        second = self.client().submit(EMPTY, ("a", b"shared"))
        impure = self.client().submit(EMPTY, ("a", b"shared"), pure=False)

        self.assertEqual(second.task_id, first.task_id)
        self.assertNotEqual(impure.task_id, first.task_id)
        self.assertEqual(second.result(timeout=60).outcome, "Completed")

    def test_a_trap_fails_the_task(self):
        future = self.cluster.submit(TRAP, ("a", b"trap"))

        with self.assertRaises(TaskFailed) as raised:
            future.result(timeout=60)

        self.assertIn("Trapped", raised.exception.outcome)

    def test_retry_exceptions_sends_the_task_again(self):
        future = self.cluster.submit(TRAP, ("a", b"again"), retries=1, retry_exceptions=True)
        first = future.task_id

        self.assertIsNotNone(future.exception(timeout=60))
        self.assertNotEqual(future.task_id, first)

    def test_refuses_at_once_what_no_node_serves(self):
        with self.assertRaises(Unschedulable):
            self.cluster.submit(EMPTY, memory="1000g")

        with self.assertRaises(Unschedulable):
            self.cluster.submit(EMPTY, runs_on="quantum")

        with self.assertRaises(Unschedulable):
            self.cluster.run("echo never", runs_on="quantum")

    def test_the_server_refuses_what_no_node_serves(self):
        with mock.patch.object(Cluster, "_require"), self.assertRaises(Unschedulable):
            self.cluster.submit(EMPTY, memory="1000g")

    def test_an_unchecked_task_waits_for_a_node(self):
        future = self.cluster.submit(EMPTY, runs_on="late", check=False)

        self.assertEqual(future.status(), "pending")

        self.agent("late")

        self.assertEqual(future.result(timeout=60).outcome, "Completed")

    def test_validation_compares_the_results_of_two_nodes(self):
        self.agent("second")

        result = self.cluster.submit(EMPTY, ("a", b"checked"), validate=True).result(timeout=60)

        self.assertTrue(result.validated)
        self.assertFalse(self.cluster.submit(EMPTY, ("a", b"checked")).result(timeout=60).validated)

        with self.assertRaises(Unschedulable):
            self.cluster.submit(EMPTY, runs_on="second", validate=True)

    def test_refuses_a_bad_token(self):
        with self.assertRaises(ServerError) as raised:
            Cluster(self.url, "short").nodes()

        self.assertEqual(raised.exception.status, 401)

    def test_runs_commands_with_their_environment(self):
        command = "echo shard $SHARD" if os.name != "nt" else "echo shard %SHARD%"
        job = self.cluster.map_run(command, [{"SHARD": 1}, {"SHARD": 2}])
        results = job.gather(timeout=60)

        self.assertEqual([result.log.strip() for result in results], ["shard 1", "shard 2"])

    def test_a_failed_command_keeps_its_log(self):
        with self.assertRaises(TaskFailed) as raised:
            self.cluster.run("echo broken && exit 3").result(timeout=60)

        self.assertEqual(raised.exception.outcome, "exit code 3")
        self.assertIn("broken", raised.exception.log)

    def test_a_short_wait_leaves_the_task_running(self):
        future = self.cluster.run("sleep 2")

        with self.assertRaises(ResultTimeout):
            future.result(timeout=0.3)

        self.assertEqual(future.result(timeout=60).outcome, "Completed")

    def test_the_task_of_a_dead_node_runs_on_another_one(self):
        doomed = self.agent("doomed")
        future = self.cluster.run("sleep 5", runs_on="doomed")
        first = future.task_id

        until(lambda: future.status() == "running")
        doomed.kill()
        doomed.wait()

        self.agent("doomed")

        self.assertEqual(future.result(timeout=90).outcome, "Completed")
        self.assertEqual(future.task_id, first)

    @unittest.skipUnless(RESIZE, "set SYNAPSE_TEST_RESIZE to the image-resize module")
    def test_downloads_the_outputs_of_a_module(self):
        inputs = [("one.png", png(64, 48)), ("two.png", png(32, 32))]
        future = self.cluster.submit(RESIZE, inputs, args=["/in", "/out", "16"])
        outputs = future.result(timeout=120).outputs

        self.assertTrue(outputs)
        self.assertTrue(all(data.startswith(b"\x89PNG") for data in outputs.values()))


if __name__ == "__main__":
    unittest.main()
