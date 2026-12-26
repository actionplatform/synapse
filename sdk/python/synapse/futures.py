import time
from dataclasses import dataclass
from urllib.parse import quote

from .errors import ResultTimeout, ServerError, TaskFailed, TaskLost

LOG_NAME = "output.log"
FIRST_POLL = 0.05

INFRASTRUCTURE = (
    "lease expired",
    "the server restarted",
    "node revoked",
    "prepare failed",
    "upload failed",
)


@dataclass(frozen=True)
class Result:
    """What a successful task produced."""

    task_id: int
    outcome: str
    outputs: dict
    agent: str
    elapsed_ms: int
    attempts: int
    validated: bool = False

    @property
    def log(self):
        return self.outputs.get(LOG_NAME, b"").decode("utf-8", "replace")


class Future:
    """A task that was sent. Its state is read from the server when asked."""

    def __init__(self, cluster, spec, inputs, job_id, task_id, retries, retry_exceptions, key):
        self.job_id = job_id
        self.task_id = task_id
        self.key = key
        self._cluster = cluster
        self._spec = spec
        self._inputs = inputs
        self._retries = retries
        self._retry_exceptions = retry_exceptions
        self._status = "pending"
        self._result = None
        self._error = None

    def status(self):
        refresh([self])

        return self._status

    def done(self):
        refresh([self])

        return self._finished()

    def result(self, timeout=None):
        """Waits for the task and returns its Result, or raises TaskFailed."""
        error = self.exception(timeout)

        if error:
            raise error

        return self._result

    def exception(self, timeout=None):
        for _ in completed([self], timeout):
            pass

        return self._error

    def _finished(self):
        return self._result is not None or self._error is not None

    def _update(self, task):
        if task is None:
            self._fail(TaskLost(self.task_id, "the server no longer has the task"), infrastructure=True)

        elif task["status"] == "done":
            self._succeed(task)

        elif task["status"] == "failed":
            outcome = task["outcome"] or "unknown"
            error = TaskFailed(self.task_id, outcome, self._log(task))
            self._fail(error, infrastructure=outcome.startswith(INFRASTRUCTURE))

        else:
            self._status = task["status"]

    def _succeed(self, task):
        try:
            outputs = {name: self._download(name) for name in task["outputs"]}

        except ServerError as error:
            if error.status != 404:
                raise

            self._fail(TaskLost(self.task_id, "the results were dropped by the server"), infrastructure=True)

            return

        self._status = "done"
        self._result = Result(
            task_id=self.task_id,
            outcome=task["outcome"],
            outputs=outputs,
            agent=task["agent"],
            elapsed_ms=task["elapsed_ms"],
            attempts=task["attempts"],
            validated=task.get("validated", False),
        )
        self._inputs = None

    def _fail(self, error, infrastructure):
        if self._retries > 0 and (infrastructure or self._retry_exceptions):
            self.task_id = self._cluster._create(self._spec, self._inputs, self.job_id)
            self._retries -= 1
            self._status = "pending"

            return

        self._status = "failed"
        self._error = error
        self._inputs = None

    def _download(self, name):
        path = f"/v1/tasks/{self.task_id}/outputs/{quote(name, safe='')}"

        return self._cluster._transport.request("GET", path)

    def _log(self, task):
        if LOG_NAME not in task["outputs"]:
            return ""

        try:
            return self._download(LOG_NAME).decode("utf-8", "replace")

        except ServerError:
            return ""


class Job:
    """The futures of one `map`, in the order of its inputs."""

    def __init__(self, futures):
        self.futures = list(futures)

    def __len__(self):
        return len(self.futures)

    def __iter__(self):
        return iter(self.futures)

    def __getitem__(self, index):
        return self.futures[index]

    def done(self):
        refresh(self.futures)

        return all(future._finished() for future in self.futures)

    def as_completed(self, timeout=None):
        """Yields each future as soon as its task ends."""
        return completed(self.futures, timeout)

    def gather(self, timeout=None, return_exceptions=False):
        """Waits for every task and returns the results in the order of the inputs."""
        for future in completed(self.futures, timeout):
            if future._error and not return_exceptions:
                raise future._error

        return [future._error or future._result for future in self.futures]


def refresh(futures):
    waiting = {}

    for future in futures:
        if not future._finished():
            waiting.setdefault((future._cluster, future.job_id), {})[id(future)] = future

    for (cluster, job_id), group in waiting.items():
        tasks = {task["task_id"]: task for task in cluster._job(job_id)["tasks"]}

        for future in group.values():
            future._update(tasks.get(future.task_id))


def completed(futures, timeout):
    deadline = None if timeout is None else time.monotonic() + timeout
    waiting = list(futures)
    delay = FIRST_POLL

    while waiting:
        refresh(waiting)

        ready = [future for future in waiting if future._finished()]
        waiting = [future for future in waiting if not future._finished()]

        yield from ready

        if not waiting:
            break

        if ready:
            delay = FIRST_POLL

        pause = delay

        if deadline is not None:
            remaining = deadline - time.monotonic()

            if remaining <= 0:
                raise ResultTimeout(f"{len(waiting)} tasks are not finished")

            pause = min(pause, remaining)

        time.sleep(pause)

        delay = min(delay * 2, waiting[0]._cluster.poll_interval)
