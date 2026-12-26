class SynapseError(Exception):
    """Base class of every error raised by the SDK."""


class ServerError(SynapseError):
    """The server refused a request. `status` is None when it could not be reached."""

    def __init__(self, status, reason):
        self.status = status
        self.reason = reason

        super().__init__(f"server answered {status}: {reason}" if status else reason)


class Unschedulable(SynapseError):
    """No node of the cluster can serve the request."""


class TaskFailed(SynapseError):
    """The task ended without success."""

    def __init__(self, task_id, outcome, log=""):
        self.task_id = task_id
        self.outcome = outcome
        self.log = log

        super().__init__(f"task {task_id} failed: {outcome}")


class TaskLost(TaskFailed):
    """The server no longer has the task or its results."""


class ResultTimeout(SynapseError, TimeoutError):
    """The result was not ready in time. The task keeps running."""
