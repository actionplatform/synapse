from typing import Any, Dict, Optional
from urllib.parse import quote

from .errors import ServerError, Unschedulable
from .spec import Spec
from .transport import Transport


class Tasks:
    """The task requests of a server."""

    def __init__(self, transport: Transport) -> None:
        self.transport = transport

    def job(self, job_id: str) -> Dict[str, Any]:
        return self.transport.json("GET", f"/v1/jobs/{job_id}")

    def existing(self, job_id: str) -> Optional[int]:
        for task in self.job(job_id)["tasks"]:
            if task["status"] in ("pending", "running", "done"):
                return task["task_id"]

        return None

    def create(self, spec: Spec, files: Dict[str, bytes], job_id: str) -> int:
        try:
            task = self.transport.json("POST", "/v1/tasks", spec.payload(job_id, files))

        except ServerError as error:
            if error.status == 422 and error.reason.startswith(("no node", "no two nodes")):
                raise Unschedulable(error.reason) from None

            raise

        task_id = task["task_id"]

        for name, content in files.items():
            path = f"/v1/tasks/{task_id}/inputs/{quote(name, safe='')}"
            self.transport.request("PUT", path, content, "application/octet-stream")

        self.transport.request("POST", f"/v1/tasks/{task_id}/ready")

        return task_id

    def download(self, task_id: int, name: str) -> bytes:
        return self.transport.request("GET", f"/v1/tasks/{task_id}/outputs/{quote(name, safe='')}")
