import hashlib
import json
import math
import os
import re
from dataclasses import dataclass, field

from .errors import Unschedulable

MAX_NAME = 255
FUEL = (2**64 - 1) // 2
UNITS = {"": 1.0, "b": 1 / 2**20, "k": 1 / 1024, "m": 1.0, "g": 1024.0, "t": 1024.0**2}


@dataclass(frozen=True)
class Spec:
    module_sha: str = ""
    args: tuple = ()
    command: str = None
    image: str = None
    env: dict = field(default_factory=dict)
    runs_on: tuple = ()
    memory_mb: int = 0
    cpu: int = 1
    timeout: int = 300
    wait_for_node: bool = False
    validate: bool = False
    requires: tuple = ()
    disk_mb: int = 0

    def payload(self, job_id, input_names):
        content = {
            "job_id": job_id,
            "module_sha": self.module_sha,
            "args": list(self.args),
            "input_names": list(input_names),
            "limits": {
                "memory_mb": self.memory_mb,
                "fuel": 0 if self.command else FUEL,
                "timeout_secs": self.timeout,
            },
            "command": self.command,
            "runs_on": list(self.runs_on),
            "image": self.image,
            "env": self.env,
            "wait_for_node": self.wait_for_node,
        }

        if self.validate:
            content["validate"] = True

        if self.requires:
            content["requires"] = list(self.requires)

        if self.disk_mb:
            content["disk_mb"] = self.disk_mb

        return content

    def key(self, inputs):
        content = self.payload("", sorted(inputs))
        del content["wait_for_node"]
        content["inputs"] = {name: hashlib.sha256(data).hexdigest() for name, data in inputs.items()}
        canonical = json.dumps(content, sort_keys=True, separators=(",", ":"))

        return hashlib.sha256(canonical.encode()).hexdigest()

    def feasible(self, node):
        return (
            node["state"] != "lost"
            and node["memory_mb"] >= self.memory_mb
            and node["cpus"] >= self.cpu
            and ((node.get("usage") or {}).get("disk_total_mb") or self.disk_mb) >= self.disk_mb
            and set(self.runs_on) <= set(node.get("labels", []))
            and set(self.requires) <= {tool["name"] for tool in node.get("tools", [])}
            and (self.command is None or node.get("shell", False))
        )

    def require_node(self, nodes):
        able = [node for node in nodes if self.feasible(node)]

        if self.validate and able and len({node.get("key") for node in able}) < 2:
            raise Unschedulable("no two nodes can run this task, and validation compares the results of two")

        if able:
            return

        needs = [f"{self.memory_mb} MB of memory", f"{self.cpu} cpu"]

        if self.disk_mb:
            needs.append(f"{self.disk_mb} MB of disk")

        if self.runs_on:
            needs.append(f"labels {list(self.runs_on)}")

        if self.requires:
            needs.append(f"tools {list(self.requires)}")

        if self.command is not None:
            needs.append("shell tasks allowed")

        raise Unschedulable(f"no node can run this task: it needs {', '.join(needs)}")


def memory_mb(value, name="memory"):
    if value is None:
        return 0

    if isinstance(value, str):
        match = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*(?:([kmgt])i?b?|(b))?\s*", value.lower())

        if not match:
            raise ValueError(f"bad {name} {value!r}, use '256MB' or '8g'")

        value = float(match[1]) * UNITS[match[2] or match[3] or ""]

    if value <= 0:
        raise ValueError(f"{name} must be positive")

    return math.ceil(value)


def cores(value):
    if value < 1:
        raise ValueError("cpu must be positive")

    if value > 1:
        raise Unschedulable("a task runs on one core: split the work into more tasks")

    return 1


def seconds(value):
    if value <= 0:
        raise ValueError("timeout must be positive")

    return math.ceil(value)


def tools(requires):
    if isinstance(requires, str):
        requires = [requires]

    return tuple(sorted(set(requires)))


def labels(runs_on, image=None):
    if isinstance(runs_on, str):
        runs_on = [runs_on]

    wanted = set(runs_on)

    if image:
        wanted.add("docker")

    return tuple(sorted(wanted))


def read_inputs(value):
    """Turns a path, a (name, bytes) pair, a dict or a list of these into {name: bytes}."""
    return {name: read_bytes(source) for name, source in input_sources(value).items()}


def input_sources(value):
    """The names of the inputs of a task, and where the content of each comes from."""
    if value is None:
        return {}

    if isinstance(value, dict):
        items = list(value.items())

    elif isinstance(value, list):
        items = [_input(item) for item in value]

    else:
        items = [_input(value)]

    files = {}

    for name, source in items:
        if not _safe(name):
            raise ValueError(f"bad input name {name!r}")

        if name in files:
            raise ValueError(f"two inputs are named {name!r}")

        files[name] = source

    return files


def read_bytes(source):
    if isinstance(source, (bytes, bytearray)):
        return bytes(source)

    with open(source, "rb") as file:
        return file.read()


def size(source):
    return len(source) if isinstance(source, (bytes, bytearray)) else os.path.getsize(source)


def _input(item):
    if isinstance(item, tuple):
        return item

    if isinstance(item, (str, os.PathLike)):
        return os.path.basename(os.fspath(item)), item

    raise TypeError("an input is a path or a (name, bytes) pair")


def _safe(name):
    return (
        isinstance(name, str)
        and name not in ("", ".", "..")
        and len(name.encode()) <= MAX_NAME
        and not set(name) & set("/\\:\0")
    )
