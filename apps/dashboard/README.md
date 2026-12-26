# synapse web

Web interface for a Synapse server.

```sh
npm install
SYNAPSE_API=http://127.0.0.1:7878 npm run dev
```

Open http://localhost:3000 and choose **Create a cluster**. The browser generates the admin token and shows it once: it is the only key to that cluster. To come back, sign in with it.

**Nodes > Add a machine** shows the command that joins a computer to the cluster. It uses the join token, which cannot read results or send work.

`SYNAPSE_API` is also the address shown to agents, so it must be reachable from the machines. In production it is set in `[deploy.targets.env]` of `platform.toml`.

The browser calls `/v1/*` on this app, which forwards the request to `SYNAPSE_API`.
**Jobs > View log** shows the output of a task. While a shell or Docker task runs, it refreshes on its own and shows the last 64 KiB; this needs a server and agents with live logs.
Workflow stages are coordinated by the open tab: closing it stops the stages that were not sent yet.

## Checks

The checks run on [ci-runner](https://github.com/actionplatform/ci-runner), started by hand:

```bash
gh workflow run synapse-web.yml -R actionplatform/ci-runner -f commit=<full sha>
```
