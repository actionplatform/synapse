# Synapse dashboard

Web interface for a Synapse server.

```sh
npm install
SYNAPSE_API=http://127.0.0.1:7878 npm run dev
```

Open http://localhost:3000 and choose **Create a cluster**. It takes an email and a password, which sign you in later. The browser also generates an admin token for scripts and shows it once. **Account** changes the password, or gives an owner to a cluster that has none.

**Forgot the password?** emails a link to `/reset` when the server has [SMTP](../../docs/deployment.md#password-recovery).

**Nodes > Add a machine** shows the command that joins a computer to the cluster. It uses the join token, which cannot read results or send work.

`SYNAPSE_API` is also the address shown to agents, so it must be reachable from the machines. In production it is set on the deploy target, outside the repository.

The browser calls `/v1/*` on this app, which forwards the request to `SYNAPSE_API` with the address of the visitor in `x-synapse-visitor`. See [Limits](../../docs/deployment.md#limits) for when the server believes it.
**Jobs > View log** shows the output of a task. While a shell or Docker task runs, it refreshes on its own and shows the last 64 KiB; this needs a server and agents with live logs.

**Workflows** runs the YAML of Synapse, a GitHub Actions workflow or a declarative Jenkinsfile, translated in the browser by `features/workflows/translate`. [Workflows](../../docs/workflows.md#github-actions-and-jenkins) lists what is supported.

Workflows run in the server: the page sends the whole file once, shows the stages live and can cancel a run. Closing it stops nothing. This needs a server newer than 0.6.0.

## Checks

```sh
npm run typecheck
npm test
npm run build
```

`SYNAPSE_NETWORK=1 npm test` also downloads Python, Node.js and an action and runs them. `SYNAPSE_SH` is the path of a BusyBox to use as the shell, as on Windows.
