import json
import os
import uuid
from collections import OrderedDict
from dataclasses import replace
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple, Union

from .errors import Unschedulable
from .futures import Future, Job
from .spec import Spec, cores, labels, memory_mb, read_bytes, read_inputs, seconds, tools
from .tasks import Tasks
from .transport import Transport

DEFAULT_URL = "http://127.0.0.1:7878"
JOIN_PREFIX = "syn_join_"
REMEMBERED = 1024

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
            self._require(spec, [data, *files.values()])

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
        tasks = [read_inputs(item) for item in inputs]

        if check:
            self._require(spec, [data, *(content for files in tasks for content in files.values())])

        spec = replace(self._upload(data, spec), wait_for_node=not check)
        batch = f"sdk-map-{uuid.uuid4().hex}"

        return Job(self._send(spec, files, retries, retry_exceptions, pure, batch) for files in tasks)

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
    ) -> Future:
        """Sends one shell or Docker command to a node that runs commands."""
        spec = self._command(command, image, env, cpu, memory, timeout, runs_on, requires)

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
    ) -> Job:
        """Sends the command once per environment of `envs` and returns a Job."""
        specs = [
            replace(self._command(command, image, env, cpu, memory, timeout, runs_on, requires), wait_for_node=not check)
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
        )

    def _require(self, spec: Spec, files: Sequence[bytes]) -> None:
        spec.require_node(self.nodes())

        if not files:
            return

        limit = self.info()["max_upload_bytes"]

        if any(len(content) > limit for content in files):
            raise Unschedulable(f"a file is larger than the {limit} bytes the server accepts")

    def _upload(self, data: bytes, spec: Spec) -> Spec:
        response = self._transport.request("PUT", "/v1/modules", data, "application/octet-stream")

        return replace(spec, module_sha=json.loads(response)["sha"])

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
            task_id = self.tasks.create(spec, files, job_id)

            return Future(self, spec, files, job_id, task_id, retries, retry_exceptions, None)

        key = spec.key(files)
        known = self._sent.get(key)

        if known and not known.failed:
            self._sent.move_to_end(key)

            return known

        job_id = batch or f"sdk-{key}"
        task_id = None if batch else self.tasks.existing(job_id)

        if task_id is None:
            task_id = self.tasks.create(spec, files, job_id)

        future = Future(self, spec, files, job_id, task_id, retries, retry_exceptions, key)
        self._sent[key] = future
        self._sent.move_to_end(key)

        if len(self._sent) > REMEMBERED:
            self._sent.popitem(last=False)

        return future
