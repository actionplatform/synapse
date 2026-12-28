import hashlib
import json
import os
import time
import uuid
from collections import OrderedDict
from dataclasses import replace
from typing import Any, Callable, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple, Union

from .errors import ServerError, Unschedulable
from .futures import Future, Job
from .spec import (
    Spec,
    cores,
    input_sources,
    labels,
    memory_mb,
    read_bytes,
    read_inputs,
    seconds,
    size,
    tools,
)
from .tasks import Tasks
from .transport import Transport

DEFAULT_URL = "http://127.0.0.1:7878"
JOIN_PREFIX = "syn_join_"
REMEMBERED = 1024
REMEMBERED_BYTES = 256 * 2**20
MODULES = 8
FRESH_SECONDS = 2.0
NOT_UPLOADED = "the module was not uploaded"

Source = Union[str, bytes, bytearray, "os.PathLike[str]"]
Memory = Union[str, int, float]
Labels = Union[str, Iterable[str]]


class Cluster:
    """A Synapse cluster, reached with its admin token."""

    def __init__(
        self,
        url: Optional[str] = None,
        token: Optional[str] = None,
        *,
        request_timeout: float = 900,
        poll_interval: float = 2.0,
    ) -> None:
        url = url or os.environ.get("SYNAPSE_SERVER") or DEFAULT_URL
        token = token or os.environ.get("SYNAPSE_TOKEN")

        if not token:
            raise ValueError("no token: pass token= or set SYNAPSE_TOKEN")

        if token.startswith(JOIN_PREFIX):
            raise ValueError("this is a join token: the SDK needs the admin token")

        self.poll_interval = poll_interval
        self.tasks = Tasks(Transport(url, token, request_timeout))
        self._transport = self.tasks.transport
        self._session = f"sdk-session-{uuid.uuid4().hex}"
        self._sent: "OrderedDict[str, Future]" = OrderedDict()
        self._modules: "OrderedDict[str, bytes]" = OrderedDict()
        self._answers: Dict[str, Tuple[float, Any]] = {}

    def __repr__(self) -> str:
        return f"Cluster(url={self._transport.url!r})"

    def nodes(self) -> List[Dict[str, Any]]:
        return self._transport.json("GET", "/v1/nodes")

    def info(self) -> Dict[str, Any]:
        return self._transport.json("GET", "/v1/cluster")

    def submit(
        self,
        module: Source,
        inputs: Any = None,
        *,
        args: Optional[Sequence[Any]] = None,
        cpu: float = 1,
        memory: Memory = "512MB",
        timeout: float = 300,
        runs_on: Labels = (),
        retries: int = 0,
        retry_exceptions: bool = False,
        pure: bool = True,
        check: bool = True,
        validate: bool = False,
    ) -> Future:
        """Sends one WebAssembly task and returns its Future."""
        data, spec = self._module(module, args, cpu, memory, timeout, runs_on, validate)
        files = read_inputs(inputs)

        if check:
            self._require(spec, [len(data), *map(len, files.values())])

        spec = replace(self._upload(data, spec), wait_for_node=not check)

        return self._send(spec, files, retries, retry_exceptions, pure)

    def map(
        self,
        module: Source,
        inputs: Iterable[Any],
        *,
        args: Optional[Sequence[Any]] = None,
        cpu: float = 1,
        memory: Memory = "512MB",
        timeout: float = 300,
        runs_on: Labels = (),
        retries: int = 0,
        retry_exceptions: bool = False,
        pure: bool = True,
        check: bool = True,
        validate: bool = False,
    ) -> Job:
        """Sends one WebAssembly task per element of `inputs` and returns a Job."""
        data, spec = self._module(module, args, cpu, memory, timeout, runs_on, validate)
        tasks = [input_sources(item) for item in inputs]
        sizes = [size(source) for sources in tasks for source in sources.values()]

        if check:
            self._require(spec, [len(data), *sizes])

        spec = replace(self._upload(data, spec), wait_for_node=not check)
        batch = f"sdk-map-{uuid.uuid4().hex}"

        return Job(
            self._send(spec, read_inputs(sources), retries, retry_exceptions, pure, batch) for sources in tasks
        )

    def run(
        self,
        command: str,
        *,
        image: Optional[str] = None,
        env: Optional[Mapping[str, Any]] = None,
        cpu: float = 1,
        memory: Optional[Memory] = None,
        timeout: float = 3600,
        runs_on: Labels = (),
        requires: Labels = (),
        retries: int = 0,
        retry_exceptions: bool = False,
        pure: bool = False,
        check: bool = True,
        disk: Optional[Memory] = None,
    ) -> Future:
        """Sends one shell or Docker command to a node that runs commands."""
        spec = self._command(command, image, env, cpu, memory, timeout, runs_on, requires, disk)

        if check:
            self._require(spec, [])

        spec = replace(spec, wait_for_node=not check)

        return self._send(spec, {}, retries, retry_exceptions, pure)

    def map_run(
        self,
        command: str,
        envs: Iterable[Optional[Mapping[str, Any]]],
        *,
        image: Optional[str] = None,
        cpu: float = 1,
        memory: Optional[Memory] = None,
        timeout: float = 3600,
        runs_on: Labels = (),
        requires: Labels = (),
        retries: int = 0,
        retry_exceptions: bool = False,
        pure: bool = False,
        check: bool = True,
        disk: Optional[Memory] = None,
    ) -> Job:
        """Sends the command once per environment of `envs` and returns a Job."""
        specs = [
            replace(self._command(command, image, env, cpu, memory, timeout, runs_on, requires, disk), wait_for_node=not check)
            for env in envs
        ]

        if check and specs:
            self._require(specs[0], [])

        batch = f"sdk-map-{uuid.uuid4().hex}"

        return Job(self._send(spec, {}, retries, retry_exceptions, pure, batch) for spec in specs)

    def _module(
        self,
        module: Source,
        args: Optional[Sequence[Any]],
        cpu: float,
        memory: Memory,
        timeout: float,
        runs_on: Labels,
        validate: bool,
    ) -> Tuple[bytes, Spec]:
        data = read_bytes(module)
        name = "task" if isinstance(module, (bytes, bytearray)) else os.path.splitext(os.path.basename(module))[0]
        args = ("/in", "/out") if args is None else args

        spec = Spec(
            args=(name, *map(str, args)),
            memory_mb=memory_mb(memory) or memory_mb("512MB"),
            cpu=cores(cpu),
            timeout=seconds(timeout),
            runs_on=labels(runs_on),
            validate=validate,
        )

        return data, spec

    def _command(
        self,
        command: str,
        image: Optional[str],
        env: Optional[Mapping[str, Any]],
        cpu: float,
        memory: Optional[Memory],
        timeout: float,
        runs_on: Labels,
        requires: Labels = (),
        disk: Optional[Memory] = None,
    ) -> Spec:
        if not command:
            raise ValueError("the command is empty")

        return Spec(
            command=command,
            image=image,
            env={key: str(value) for key, value in (env or {}).items()},
            memory_mb=memory_mb(memory),
            cpu=cores(cpu),
            timeout=seconds(timeout),
            runs_on=labels(runs_on, image),
            requires=tools(requires),
            disk_mb=memory_mb(disk, "disk"),
        )

    def _require(self, spec: Spec, sizes: Sequence[int]) -> None:
        try:
            spec.require_node(self._recent("nodes", self.nodes))

        except Unschedulable:
            self._answers.pop("nodes", None)
            spec.require_node(self._recent("nodes", self.nodes))

        if not sizes:
            return

        limit = self._recent("info", self.info)["max_upload_bytes"]

        if any(length > limit for length in sizes):
            raise Unschedulable(f"a file is larger than the {limit} bytes the server accepts")

    def _recent(self, name: str, ask: Callable[[], Any]) -> Any:
        """The answer of the server, asked again only when the last one is old."""
        kept = self._answers.get(name)

        if kept and time.monotonic() - kept[0] < FRESH_SECONDS:
            return kept[1]

        answer = ask()
        self._answers[name] = (time.monotonic(), answer)

        return answer

    def _upload(self, data: bytes, spec: Spec) -> Spec:
        sha = hashlib.sha256(data).hexdigest()

        if sha not in self._modules:
            sha = self._put_module(data)

        self._modules.move_to_end(sha)

        return replace(spec, module_sha=sha)

    def _put_module(self, data: bytes) -> str:
        response = self._transport.request("PUT", "/v1/modules", data, "application/octet-stream")
        sha = json.loads(response)["sha"]
        self._modules[sha] = data

        if len(self._modules) > MODULES:
            self._modules.popitem(last=False)

        return sha

    def create(self, spec: Spec, files: Dict[str, bytes], job_id: str) -> int:
        """Creates a task, and sends its module again when the server dropped it."""
        try:
            return self.tasks.create(spec, files, job_id)

        except ServerError as error:
            data = self._modules.get(spec.module_sha)

            if error.status != 422 or error.reason != NOT_UPLOADED or data is None:
                raise

            self._put_module(data)

            return self.tasks.create(spec, files, job_id)

    def trim(self) -> None:
        """Forgets the oldest finished tasks while the remembered outputs take too much memory."""
        kept = list(self._sent.items())
        total = sum(future.size for _, future in kept)

        for key, future in kept:
            if total <= REMEMBERED_BYTES:
                return

            if future.size:
                total -= future.size
                self._sent.pop(key, None)

    def _send(
        self,
        spec: Spec,
        files: Dict[str, bytes],
        retries: int,
        retry_exceptions: bool,
        pure: bool,
        batch: Optional[str] = None,
    ) -> Future:
        if retries < 0:
            raise ValueError("retries cannot be negative")

        if not pure:
            job_id = batch or self._session
            task_id = self.create(spec, files, job_id)

            return Future(self, spec, files, job_id, task_id, retries, retry_exceptions, None)

        key = spec.key(files)
        known = self._sent.get(key)

        if known and not known.failed:
            self._sent.move_to_end(key)

            return known

        job_id = batch or f"sdk-{key}"
        task_id = None if batch else self.tasks.existing(job_id)

        if task_id is None:
            task_id = self.create(spec, files, job_id)

        future = Future(self, spec, files, job_id, task_id, retries, retry_exceptions, key)
        self._sent[key] = future
        self._sent.move_to_end(key)

        if len(self._sent) > REMEMBERED:
            self._sent.popitem(last=False)

        return future
