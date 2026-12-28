import time
from collections import Counter
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Dict, Iterable, Iterator, List, Optional

from .errors import ResultTimeout, ServerError, TaskFailed, TaskLost
from .spec import Spec

if TYPE_CHECKING:
    from .cluster import Cluster

LOG_NAME = "output.log"
FIRST_POLL = 0.05

INFRASTRUCTURE = (
    "lease expired",
    "the server restarted",
    "node revoked",
    "the node left",
    "the node joined again",
    "prepare failed",
    "upload failed",
)


@dataclass(frozen=True)
class Result:
    """What a successful task produced."""

    task_id: int
    outcome: str
    outputs: Dict[str, bytes]
    agent: str
    elapsed_ms: int
    attempts: int
    validated: bool = False

    @property
    def log(self) -> str:
        return self.outputs.get(LOG_NAME, b"").decode("utf-8", "replace")


class Future:
    """A task that was sent. Its state is read from the server when asked."""

    def __init__(
        self,
        cluster: "Cluster",
        spec: Spec,
        inputs: Optional[Dict[str, bytes]],
        job_id: str,
        task_id: int,
        retries: int,
        retry_exceptions: bool,
        key: Optional[str],
    ) -> None:
        self.job_id = job_id
        self.task_id = task_id
        self.key = key
        self.cluster = cluster
        self._spec = spec
        self._inputs = inputs if retries > 0 else None
        self._since = 0
        self._retries = retries
        self._retry_exceptions = retry_exceptions
        self._status = "pending"
        self._result: Optional[Result] = None
        self._error: Optional[TaskFailed] = None

    @property
    def size(self) -> int:
        """The bytes of the outputs that the future holds."""
        return sum(map(len, self._result.outputs.values())) if self._result else 0

    @property
    def failed(self) -> bool:
        return self._error is not None

    def status(self) -> str:
        list(refresh([self]))

        return self._status

    def done(self) -> bool:
        list(refresh([self]))

        return self.finished()

    def result(self, timeout: Optional[float] = None) -> Result:
        """Waits for the task and returns its Result, or raises TaskFailed."""
        error = self.exception(timeout)

        if error:
            raise error

        return self._result

    def exception(self, timeout: Optional[float] = None) -> Optional[TaskFailed]:
        for _ in completed([self], timeout):
            pass

        return self._error

    def finished(self) -> bool:
        return self._result is not None or self._error is not None

    def update(self, task: Optional[Dict[str, Any]]) -> None:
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

    def _succeed(self, task: Dict[str, Any]) -> None:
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
        self.cluster.trim()

    def _fail(self, error: TaskFailed, infrastructure: bool) -> None:
        if self._retries > 0 and (infrastructure or self._retry_exceptions):
            self.task_id = self.cluster.create(self._spec, self._inputs or {}, self.job_id)
            self._retries -= 1
            self._status = "pending"

            return

        self._status = "failed"
        self._error = error
        self._inputs = None

    def _download(self, name: str) -> bytes:
        return self.cluster.tasks.download(self.task_id, name)

    def _log(self, task: Dict[str, Any]) -> str:
        if LOG_NAME not in task["outputs"]:
            return ""

        try:
            return self._download(LOG_NAME).decode("utf-8", "replace")

        except ServerError:
            return ""


class Job:
    """The futures of one `map`, in the order of its inputs."""

    def __init__(self, futures: Iterable[Future]) -> None:
        self.futures = list(futures)

    def __len__(self) -> int:
        return len(self.futures)

    def __iter__(self) -> Iterator[Future]:
        return iter(self.futures)

    def __getitem__(self, index: int) -> Future:
        return self.futures[index]

    def done(self) -> bool:
        list(refresh(self.futures))

        return all(future.finished() for future in self.futures)

    def as_completed(self, timeout: Optional[float] = None) -> Iterator[Future]:
        """Yields each future as soon as its task ends."""
        return completed(self.futures, timeout)

    def gather(self, timeout: Optional[float] = None, return_exceptions: bool = False) -> List[Any]:
        """Waits for every task and returns the results in the order of the inputs."""
        for future in completed(self.futures, timeout):
            if future._error and not return_exceptions:
                raise future._error

        return [future._error or future._result for future in self.futures]


def refresh(futures: Iterable[Future]) -> Iterator[Future]:
    """Reads the state of the open futures, and yields each one as soon as it is known to be finished."""
    waiting: Dict[Any, Dict[int, Future]] = {}

    for future in futures:
        if not future.finished():
            waiting.setdefault((future.cluster, future.job_id), {})[id(future)] = future

    for (cluster, job_id), group in waiting.items():
        for future in _read(cluster, job_id, list(group.values())):
            if future.finished():
                yield future


def _read(cluster: "Cluster", job_id: str, group: List[Future]) -> Iterator[Future]:
    """Updates the futures of one job, one at a time, and yields each after its update."""
    if len(group) == 1:
        group[0].update(cluster.tasks.one(job_id, group[0].task_id))

        yield group[0]

        return

    asked = {id(future): future.task_id for future in group}
    answer = cluster.tasks.job(job_id, min(future._since for future in group))
    now = answer.get("now")
    tasks = {task["task_id"]: task for task in answer["tasks"]}

    if now is not None:
        open_tasks = answer["staging"] + answer["pending"] + answer["running"]

        if sum(future.task_id not in tasks for future in group) > open_tasks:
            now = None
            tasks = {task["task_id"]: task for task in cluster.tasks.job(job_id)["tasks"]}

    for future in group:
        if not future.finished() and future.task_id == asked[id(future)]:
            if now is not None and future.task_id not in tasks:
                future._since = now

            else:
                future.update(tasks.get(future.task_id))

        yield future


def completed(futures: Iterable[Future], timeout: Optional[float]) -> Iterator[Future]:
    deadline = None if timeout is None else time.monotonic() + timeout
    waiting = list(futures)
    copies = Counter(map(id, waiting))
    delay = FIRST_POLL

    yield from (future for future in waiting if future.finished())

    waiting = [future for future in waiting if not future.finished()]

    while waiting:
        for future in refresh(waiting):
            yield from [future] * copies[id(future)]

        waiting = [future for future in waiting if not future.finished()]

        if not waiting:
            break

        pause = delay

        if deadline is not None:
            remaining = deadline - time.monotonic()

            if remaining <= 0:
                raise ResultTimeout(f"{len(waiting)} tasks are not finished")

            pause = min(pause, remaining)

        time.sleep(pause)

        delay = min(delay * 2, waiting[0].cluster.poll_interval)
