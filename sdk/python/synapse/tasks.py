import uuid
from typing import Any, Dict, Optional
from urllib.parse import quote

from .errors import ServerError, Unschedulable
from .spec import Spec
from .transport import Transport

SENT = "the task was already sent"


class Tasks:
    """The task requests of a server."""

    def __init__(self, transport: Transport) -> None:
        self.transport = transport

    def job(self, job_id: str, since: Optional[int] = None) -> Dict[str, Any]:
        """The counts of a job and its tasks. With `since`, only those that ended at or after that time."""
        query = "" if since is None else f"?since={since}"

        return self.transport.json("GET", f"/v1/jobs/{job_id}{query}")

    def one(self, job_id: str, task_id: int) -> Optional[Dict[str, Any]]:
        try:
            return self.transport.json("GET", f"/v1/history/{job_id}/tasks/{task_id}")

        except ServerError as error:
            if error.status != 404:
                raise

            return None

    def existing(self, job_id: str) -> Optional[int]:
        for task in self.job(job_id)["tasks"]:
            if task["status"] in ("pending", "running", "done"):
                return task["task_id"]

        return None

    def create(self, spec: Spec, files: Dict[str, bytes], job_id: str) -> int:
        payload = {**spec.payload(job_id, files), "request_key": f"sdk-{uuid.uuid4().hex}"}

        try:
            task = self.transport.json("POST", "/v1/tasks", payload, repeatable=True)

        except ServerError as error:
            if error.status == 422 and error.reason.startswith(("no node", "no two nodes")):
                raise Unschedulable(error.reason) from None

            raise

        task_id = task["task_id"]

        for name, content in files.items():
            path = f"/v1/tasks/{task_id}/inputs/{quote(name, safe='')}"
            self.transport.request("PUT", path, content, "application/octet-stream")

        try:
            self.transport.request("POST", f"/v1/tasks/{task_id}/ready", repeatable=True)

        except ServerError as error:
            if error.status != 409 or error.reason != SENT:
                raise

        return task_id

    def download(self, task_id: int, name: str) -> bytes:
        return self.transport.request("GET", f"/v1/tasks/{task_id}/outputs/{quote(name, safe='')}")
