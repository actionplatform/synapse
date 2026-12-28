# Privacy and error reports

This page covers what the Synapse programs report about themselves. What the hosted service at `server.synapsecloud.dev` keeps is in the [privacy policy of Synapse Cloud](https://app.synapsecloud.dev/privacy).

Error reports go to [Sentry](https://sentry.io), a service of Functional Software, Inc., in the United States. There is no analytics, no session replay and no log forwarding.

## Who reports

| Program | Reports | Turn it off or on |
|---|---|---|
| `synapse` and the desktop app of an official release | Panics, and the stop of an agent or a server because of an error, to the Synapse project | `SYNAPSE_TELEMETRY=0` turns it off |
| The same programs built from source | Nothing | The address of the project is set only when a release is built |
| `synapse server` | Nothing, unless its operator names a Sentry project | `SENTRY_DSN` turns it on |

`synapse server` never uses the project of the release. With `SENTRY_DSN` set, it reports panics, the stop of the server, requests answered with status 500, and the timing of a part of the requests: 1 in 10, 1 in 2 where files move, and 1 in 1000 where an agent polls.

The hosted server sets `SENTRY_DSN`.

## What a report has

- What happened: `panic` with the source file of Synapse or of a library and the line; `stopped` with the part that stopped, `agent` or `server`, and the kind of a system error, such as `PermissionDenied`; or `request` with the status, the method and the route pattern, such as `500 from POST /v1/tasks/{id}/complete`
- The stack of the code: names of functions, and source files and lines when the release has them
- The program and its version, the environment (`SENTRY_ENVIRONMENT`), the operating system and processor architecture, the name and version of the Sentry SDK, the time and an identifier of the report
- For a timed request of a server with `SENTRY_DSN`: the method, the route pattern, when it started and ended, and identifiers of the trace

## What a report never has

Commands, task logs, contents or names of your files, the messages of errors and panics, values of variables, tokens, keys, passwords, request bodies, headers, IP addresses, the name of your machine, emails or any identifier of a person or a machine.

As with any connection, Sentry sees the IP address that a report comes from.
