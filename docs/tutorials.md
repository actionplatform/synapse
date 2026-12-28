# Tutorials

Step-by-step guides. Each one starts from nothing and ends with something that runs.

> **Read this first.** Every `synapse agent` runs shell commands with the permissions of its user, without a sandbox. Whoever holds the admin token, the owner's password or a connected assistant can run any command on your machines. See [Security](security.md).

| Order | Tutorial | You end with |
|---|---|---|
| 1 | [First cluster](tutorial-first-cluster.md) | A server, one agent and a command that ran |
| 2 | [Add machines](tutorial-add-machines.md) | Windows, Linux, macOS and Android machines in the cluster |
| 3 | [Run work](tutorial-run-work.md) | Commands, a parallel test suite, a WebAssembly job and a workflow |
| 4 | [Import a pipeline](tutorial-import-pipelines.md) | A GitHub Actions workflow or a Jenkinsfile running on your machines |
| 5 | [Connect an assistant](tutorial-connect-assistant.md) | Claude, ChatGPT, Codex, Gemini, Cursor or VS Code driving the cluster |
| 6 | [Self-host the server](tutorial-self-host.md) | A server that survives restarts and that you can upgrade |

Something does not work? Go to [Troubleshooting](troubleshooting.md), which is listed by symptom.
