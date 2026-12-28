# Changelog

## v0.20.0 — 2026-12-28

### Features
- **server:** metrics for the operator, a readiness check and logs with levels (#323) (#377)

### Bug Fixes
- **desktop:** no slow work under the session lock, time limits and cached assets (#328) (#363)

### Build
- smaller release, one toolchain, arm64 image and a small machine profile (#333) (#368)

## v0.19.0 — 2026-12-28

### Features
- report errors and panics to Sentry, with strict privacy (#267) (#268)

## v0.18.2 — 2026-12-28

### Refactoring
- group the code into server, client and shared (#142) (#258)

## v0.18.1 — 2026-12-28

### Features
- **desktop:** build the dashboard that translates pipelines with the server (#145) (#256)

### Refactoring
- **core:** move the business rules into one crate (#146) (#254)

## v0.18.0 — 2026-12-27

### Features
- translate pipelines on the server and in the command line (#145) (#246)

## v0.17.2 — 2026-12-27

## v0.17.1 — 2026-12-27

## v0.17.0 — 2026-12-27

### Features
- report the tools of each machine, route by them and install missing ones (#214) (#216)
- speak gRPC between agent and server, beside the HTTP API (#189) (#218)

## v0.16.0 — 2026-12-27

### Features
- give applications keys with limits, and let machines run only containers (#186, #187, #188) (#212)

## v0.15.0 — 2026-12-27

### Features
- follow Docker without a restart, and offer to install or start it (#206) (#210)

## v0.14.0 — 2026-12-27

### Features
- keep a cache on each machine and pass files between stages (#184, #185) (#208)
- limit the processors, the memory and the hours of a node (#174) (#197)

## v0.13.0 — 2026-12-27

### Build
- lock the packages the agent needs without the Android app (#179) (#205)

## v0.12.0 — 2026-12-27

### Bug Fixes
- move the tasks of a lost or revoked node and stop a revoked machine (#170) (#176)

### CI
- check formatting and lints on pull requests (#165) (#168)

## v0.11.1 — 2026-12-27

### Features
- **desktop:** build the dashboard from the single synapse-cloud app (#159) (#160)

## v0.11.0 — 2026-12-27

### Breaking Changes
- rename the application identifiers to dev.synapsecloud.synapse (#155)
- **server:** give each cluster an owner with an email and a password (#134) (#139)
- **agent:** always run shell commands (#119)

### Features
- keep the state of a local server in SQLite by default (#118) (#120)
- add a desktop app that runs a server or joins a cluster (#111) (#114)

### Bug Fixes
- resolve the code quality findings in the Rust code (#147) (#148)
- **desktop:** ship busybox with the windows installer (#130) (#131)

### Chores
- point the repository back at actionplatform (#125) (#126)
