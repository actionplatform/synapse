# Changelog

## v0.4.0 — 2026-12-26

### Features
- **cli:** submit any input file, not only PNG (#24) (#25)
- show the output of running tasks while they run (#22)
- **sdk:** add the Python SDK (#23)

## v0.3.0 — 2026-12-26

### Features
- **server:** keep the state in PostgreSQL when DATABASE_URL is set (#16)

### CI
- build and publish the Windows installer (#17) (#18)

## v0.2.0 — 2026-12-26

### Breaking Changes
- host isolated clusters with no token on the server (#12) (#13)

## v0.1.0 — 2026-12-26

### Features
- publish a container image of the server and deploy it to Dokploy (#6)
- add authentication, node identity and distributed workflows (#4)
- run shell commands on opted-in agents
- **dashboard:** adopt website design and list tasks in a table
- **website:** add landing page and docs site rendered from markdown
- **examples:** add image-resize task
- **bench:** add runtime benchmark tool
- **cli:** add synapse command line
- **agent:** add pull-based agent
- **server:** add coordination server with web dashboard
- **protocol:** add wire types and http client
- **runtime:** add wasmtime sandbox with memory, fuel and time limits

### Bug Fixes
- **website:** point links to FernandoCelmer/synapse

### Docs
- add Apache-2.0 license and fix stale security and CLI docs (#10)
- rewrite README for accuracy and discoverability (#7) (#8)
- remove links to untracked planning notes
- add documentation set
- add readme

### Build
- **windows:** add NSIS installer for the agent

### CI
- point site and links to actionplatform/synapse
- use fernandocelmer pages url
- add github pages workflow

### Chores
- adopt the platform configuration (#2)
- ignore docs.md
- add cargo workspace and gitignore
