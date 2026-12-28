import unittest

from synapse import Cluster, TaskFailed, TaskLost, Unschedulable
from synapse.cluster import REMEMBERED
from synapse.futures import Future
from synapse.spec import Spec


class Retrying(Cluster):
    def __init__(self, outcomes):
        super().__init__(token="t" * 40, poll_interval=0.01)

        self.tasks = Scripted(outcomes)


class Scripted:
    def __init__(self, outcomes):
        self.outcomes = list(outcomes)
        self.created = 0

    def one(self, job_id, task_id):
        return next(iter(self.job(job_id)["tasks"]), None)

    def job(self, job_id, since=None):
        outcome = self.outcomes.pop(0)

        if outcome is None:
            return {"tasks": []}

        return {
            "tasks": [
                {
                    "task_id": self.created,
                    "status": "done" if outcome == "Completed" else "failed",
                    "outcome": outcome,
                    "outputs": [],
                    "agent": "a",
                    "elapsed_ms": 1,
                    "attempts": 1,
                }
            ]
        }

    def create(self, spec, files, job_id):
        self.created += 1

        return self.created


def future(cluster, retries, retry_exceptions=False):
    return Future(cluster, Spec(), {}, "job", 0, retries, retry_exceptions, None)


class RetryTest(unittest.TestCase):
    def test_retries_crashes_and_expired_leases(self):
        cluster = Retrying(["lease expired, attempts exhausted", None, "Completed"])

        self.assertEqual(future(cluster, retries=2).result(timeout=5).outcome, "Completed")
        self.assertEqual(cluster.tasks.created, 2)

    def test_keeps_application_errors(self):
        cluster = Retrying(["exit code 1"])

        with self.assertRaises(TaskFailed):
            future(cluster, retries=3).result(timeout=5)

        self.assertEqual(cluster.tasks.created, 0)

    def test_retries_application_errors_on_request(self):
        cluster = Retrying(["exit code 1", "Completed"])

        future(cluster, retries=1, retry_exceptions=True).result(timeout=5)

        self.assertEqual(cluster.tasks.created, 1)

    def test_reports_a_lost_task(self):
        with self.assertRaises(TaskLost):
            future(Retrying([None]), retries=0).result(timeout=5)


class RequireTest(unittest.TestCase):
    def test_refuses_a_file_above_the_limit_of_the_server(self):
        cluster = Retrying([])
        cluster.nodes = lambda: [{"state": "online", "memory_mb": 1024, "cpus": 1}]
        cluster.info = lambda: {"max_upload_bytes": 2}

        with self.assertRaises(Unschedulable):
            cluster._require(Spec(), [3])


class RememberedTest(unittest.TestCase):
    def test_forgets_the_oldest_task(self):
        cluster = Retrying([])
        cluster.tasks.existing = lambda job_id: 1

        for index in range(REMEMBERED + 5):
            cluster._send(Spec(command=str(index)), {}, 0, False, True)

        self.assertEqual(len(cluster._sent), REMEMBERED)


if __name__ == "__main__":
    unittest.main()
