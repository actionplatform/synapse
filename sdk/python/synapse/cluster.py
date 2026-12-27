import json
import os
import uuid
from collections import OrderedDict
from dataclasses import replace
from urllib.parse import quote

from .errors import ServerError, Unschedulable
from .futures import Future, Job
from .spec import Spec, cores, labels, memory_mb, read_bytes, read_inputs, seconds
from .transport import Transport

DEFAULT_URL = "http://127.0.0.1:7878"
JOIN_PREFIX = "syn_join_"
REMEMBERED = 1024


class Cluster:
    """A Synapse cluster, reached with its admin token."""

    def __init__(self, url=None, token=None, *, request_timeout=900, poll_interval=2.0):
        url = url or os.environ.get("SYNAPSE_SERVER") or DEFAULT_URL
        token = token or os.environ.get("SYNAPSE_TOKEN")

        if not token:
            raise ValueError("no token: pass token= or set SYNAPSE_TOKEN")

        if token.startswith(JOIN_PREFIX):
            raise ValueError("this is a join token: the SDK needs the admin token")

        self.poll_interval = poll_interval
        self._transport = Transport(url, token, request_timeout)
        self._session = f"sdk-session-{uuid.uuid4().hex}"
        self._sent = OrderedDict()

    def __repr__(self):
        return f"Cluster(url={self._transport.url!r})"

    def nodes(self):
        return self._transport.json("GET", "/v1/nodes")

    def info(self):
        return self._transport.json("GET", "/v1/cluster")

    def submit(
        self,
        module,
        inputs=None,
        *,
        args=None,
        cpu=1,
        memory="512MB",
        timeout=300,
        runs_on=(),
        retries=0,
        retry_exceptions=False,
        pure=True,
        check=True,
        validate=False,
    ):
        """Sends one WebAssembly task and returns its Future."""
        data, spec = self._module(module, args, cpu, memory, timeout, runs_on, validate)
        files = read_inputs(inputs)

        if check:
            self._require(spec, [data, *files.values()])

        spec = replace(self._upload(data, spec), wait_for_node=not check)

        return self._send(spec, files, retries, retry_exceptions, pure)

    def map(
        self,
        module,
        inputs,
        *,
        args=None,
        cpu=1,
        memory="512MB",
        timeout=300,
        runs_on=(),
        retries=0,
        retry_exceptions=False,
        pure=True,
        check=True,
        validate=False,
    ):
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
        command,
        *,
        image=None,
        env=None,
        cpu=1,
        memory=None,
        timeout=3600,
        runs_on=(),
        retries=0,
        retry_exceptions=False,
        pure=False,
        check=True,
    ):
        """Sends one shell or Docker command to a node that runs commands."""
        spec = self._command(command, image, env, cpu, memory, timeout, runs_on)

        if check:
            self._require(spec, [])

        spec = replace(spec, wait_for_node=not check)

        return self._send(spec, {}, retries, retry_exceptions, pure)

    def map_run(
        self,
        command,
        envs,
        *,
        image=None,
        cpu=1,
        memory=None,
        timeout=3600,
        runs_on=(),
        retries=0,
        retry_exceptions=False,
        pure=False,
        check=True,
    ):
        """Sends the command once per environment of `envs` and returns a Job."""
        specs = [
            replace(self._command(command, image, env, cpu, memory, timeout, runs_on), wait_for_node=not check)
            for env in envs
        ]

        if check and specs:
            self._require(specs[0], [])

        batch = f"sdk-map-{uuid.uuid4().hex}"

        return Job(self._send(spec, {}, retries, retry_exceptions, pure, batch) for spec in specs)

    def _module(self, module, args, cpu, memory, timeout, runs_on, validate):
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

    def _command(self, command, image, env, cpu, memory, timeout, runs_on):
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
        )

    def _require(self, spec, files):
        spec.require_node(self.nodes())

        if not files:
            return

        limit = self.info()["max_upload_bytes"]

        if any(len(content) > limit for content in files):
            raise Unschedulable(f"a file is larger than the {limit} bytes the server accepts")

    def _upload(self, data, spec):
        response = self._transport.request("PUT", "/v1/modules", data, "application/octet-stream")
        return replace(spec, module_sha=json.loads(response)["sha"])

    def _send(self, spec, files, retries, retry_exceptions, pure, batch=None):
        if retries < 0:
            raise ValueError("retries cannot be negative")

        if not pure:
            job_id = batch or self._session
            task_id = self._create(spec, files, job_id)

            return Future(self, spec, files, job_id, task_id, retries, retry_exceptions, None)

        key = spec.key(files)
        known = self._sent.get(key)

        if known and known._error is None:
            self._sent.move_to_end(key)

            return known

        job_id = batch or f"sdk-{key}"
        task_id = None if batch else self._existing(job_id)

        if task_id is None:
            task_id = self._create(spec, files, job_id)

        future = Future(self, spec, files, job_id, task_id, retries, retry_exceptions, key)
        self._sent[key] = future
        self._sent.move_to_end(key)

        if len(self._sent) > REMEMBERED:
            self._sent.popitem(last=False)

        return future

    def _existing(self, job_id):
        for task in self._job(job_id)["tasks"]:
            if task["status"] in ("pending", "running", "done"):
                return task["task_id"]

        return None

    def _create(self, spec, files, job_id):
        try:
            task = self._transport.json("POST", "/v1/tasks", spec.payload(job_id, files))

        except ServerError as error:
            if error.status == 422 and error.reason.startswith(("no node", "no two nodes")):
                raise Unschedulable(error.reason) from None

            raise

        task_id = task["task_id"]

        for name, content in files.items():
            path = f"/v1/tasks/{task_id}/inputs/{quote(name, safe='')}"
            self._transport.request("PUT", path, content, "application/octet-stream")

        self._transport.request("POST", f"/v1/tasks/{task_id}/ready")

        return task_id

    def _job(self, job_id):
        return self._transport.json("GET", f"/v1/jobs/{job_id}")
