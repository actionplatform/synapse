# Changelog

## v0.19.0 — 2026-12-28

### Features
- report errors and panics to Sentry, with strict privacy (#267) (#268)

### Bug Fixes
- **agent:** install rustup on Windows without naming a scope (#265) (#266)

### Docs
- add tutorials and troubleshooting by symptom, fix stale content (#263) (#264)

### CI
- **desktop:** stop building the macOS installers (#261) (#262)

## v0.18.2 — 2026-12-28

### Refactoring
- group the code into server, client and shared (#142) (#258)

## v0.18.1 — 2026-12-28

### Refactoring
- **core:** move the business rules into one crate (#146) (#254)

### Docs
- **security:** ask to update the agents to 0.17.2 (#240) (#250)

### Tests
- run a server and an agent end to end on Linux and Windows (#238) (#242)

## v0.18.0 — 2026-12-27

### Features
- translate pipelines on the server and in the command line (#145) (#246)

## v0.17.2 — 2026-12-27

### Bug Fixes
- **agent:** harden container variables, ignore files and application names (#240) (#243)
- **agent:** install tools on Windows without administrator rights (#239) (#241)

### Docs
- bring the documentation up to date with 0.17.1 (#236) (#237)

### Chores
- **platform:** restore platform.toml (#223) (#244)

## v0.17.1 — 2026-12-27

### Bug Fixes
- **server:** answer 404 for an unknown path again (#232) (#233)
- **agent:** skip a work directory that Windows is still deleting (#230) (#231)

### Docs
- run Android shell commands in a separate app (#227) (#228)

## v0.17.0 — 2026-12-27

### Features
- report the tools of each machine, route by them and install missing ones (#214) (#216)
- **agent:** let an embedding app give its own shell (#220) (#221)
- speak gRPC between agent and server, beside the HTTP API (#189) (#218)

### Bug Fixes
- bring the lock file to the version of the workspace (#189) (#222)

### Docs
- name 0.17.0 as the release that has gRPC (#189) (#225)

### Chores
- **platform:** remove platform.toml (#223) (#224)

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
- **server:** request keys, and logs read from a position or by their errors (#182, #183) (#203)

## v0.13.0 — 2026-12-27

### Features
- send a project folder to a command and get its files back (#179, #180) (#200)

### Refactoring
- move the Android app to the synapse-mobile repository (#201)

### Docs
- record that a single job can be cancelled (#195) (#199)

## v0.12.0 — 2026-12-27

### Features
- **server:** answer a log request as soon as there is new output (#164) (#190)

### Bug Fixes
- **agent:** report the memory, disk and battery of a phone (#175) (#191)
- keep one node for each device (#172) (#177)
- move the tasks of a lost or revoked node and stop a revoked machine (#170) (#176)

### Refactoring
- **server:** split the large modules and read database columns by name (#166) (#169)

### CI
- check formatting and lints on pull requests (#165) (#168)

## v0.11.1 — 2026-12-27

### Features
- **desktop:** build the dashboard from the single synapse-cloud app (#159) (#160)

### CI
- bring back the macOS downloads (#161) (#162)

## v0.11.0 — 2026-12-27

### Breaking Changes
- rename the application identifiers to dev.synapsecloud.synapse (#155)
- **server:** give each cluster an owner with an email and a password (#134) (#139)

### Features
- **site:** add privacy policy and terms of use (#132) (#133)
- keep the state of a local server in SQLite by default (#118) (#120)

### Bug Fixes
- resolve the code quality findings in the Rust code (#147) (#148)
- **agent:** start programs on windows without a console window (#135) (#138)
- **android:** keep a paused phone in the list of nodes (#136) (#137)
- **website:** shape the Android mock as a phone and limit mock height (#123) (#124)
- **desktop:** ship busybox with the windows installer (#130) (#131)

## v0.10.0 — 2026-12-27

### Breaking Changes
- **agent:** always run shell commands (#119)

### Features
- **dashboard:** show the workflows page as editor and job graph (#128)
- add a desktop app that runs a server or joins a cluster (#111) (#114)
- drain a node before maintenance (#97) (#109)

### Bug Fixes
- write the dashboard environment as a table and point it at the new server (#121) (#122)
- **cli:** print workflow jobs after the jobs they need (#113)

### Chores
- point the repository back at actionplatform (#125) (#126)

## v0.9.0 — 2026-12-27

### Features
- show why a task is waiting or was moved (#98) (#107)
- let jobs avoid nodes and nodes refuse jobs (#96) (#105)

## v0.8.0 — 2026-12-27

### Features
- CPU and memory requests per job (#95) (#104)

## v0.7.0 — 2026-12-27

### Breaking Changes
- **agent:** cover the cluster and the server in the signature of requests (#78) (#89)

### Features
- **dashboard:** run workflows without keeping the page open (#94) (#102)
- run workflows in the server, from the CLI (#94) (#101)

### Bug Fixes
- **runtime:** end a sleeping task at its time limit (#76) (#100)

## v0.6.0 — 2026-12-27

### Features
- show live CPU, memory and disk usage of each node (#90)
- **server:** limit the requests of each address and cluster (#77) (#87)
- **android:** run the agent on a phone under battery, heat and network rules (#38)

### Docs
- add a security policy with a private channel for reports (#79) (#85)
- name the version that brought the Windows shell (#61) (#82)

### Chores
- align platform.toml with the deployed configuration (#83) (#84)

## v0.5.1 — 2026-12-26

### Features
- **dashboard:** send a content security policy and HSTS (#71) (#73)

### Bug Fixes
- **server:** account for the real use of uploads, node keys and task lists (#70) (#80)
- **agent:** send only regular files of the output directory and keep work directories private (#69) (#75)

### CI
- limit workflow permissions and pin third-party actions (#72) (#74)

## v0.5.0 — 2026-12-26

### Features
- **server:** compare the results of a task between nodes on request (#28) (#52)
- reach a server over HTTPS from the agent and the CLI (#44) (#46)
- **server:** wait between retries, keep silent nodes and quarantine failing tasks (#27) (#39)
- **server:** place tasks by the memory each node declares (#26) (#34)
- **server:** join a cluster from a web page (#32)

### Refactoring
- move the CLI crate to apps/cli (#42)
- **githubpage:** rename apps/website to apps/githubpage (#43)
- **website:** move the site to apps/website (#37)

### Docs
- **examples:** add pipeline examples with GitHub Actions and Jenkins (#54)
- **readme:** present the project with the logo and tested examples (#58)

### Build
- declare the python-sdk and githubpage components (#45) (#47)

### CI
- attach downloads for every client platform to each release (#57)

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
