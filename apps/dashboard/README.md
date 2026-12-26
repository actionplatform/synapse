# synapse web

Web interface for a Synapse server.

```sh
npm install
SYNAPSE_API=http://127.0.0.1:7878 npm run dev
```

Open http://localhost:3000 and sign in with the server token.

The browser calls `/v1/*` on this app, which forwards the request to `SYNAPSE_API`.
Workflow stages are coordinated by the open tab: closing it stops the stages that were not sent yet.

## Checks

The checks run on [ci-runner](https://github.com/actionplatform/ci-runner), started by hand:

```bash
gh workflow run synapse-web.yml -R actionplatform/ci-runner -f commit=<full sha>
```
