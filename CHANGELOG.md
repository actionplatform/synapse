# Changelog

## v0.21.0 — 2026-12-28

### Features
- **server:** share a PostgreSQL state between several servers (#410) (#415)

### Refactoring
- **server:** load one part of the clusters of a database (#410) (#414)

### Tests
- change the servers of one PostgreSQL under load (#416)

### CI
- skip the client files on a server-only release (#412) (#413)

## v0.20.3 — 2026-12-28

### Performance
- **server:** read the tasks of finished jobs on demand (#338) (#409)
- **server:** share the variables of a stage again after a restart (#338) (#408)
- **server:** delete the files of a job in pages (#338) (#407)

### Tests
- **e2e:** bound subprocess calls and name the one that hung (#406)

## v0.20.2 — 2026-12-28

### Bug Fixes
- **server:** put back an event without two borrows of the list (#330)

### Performance
- **core:** search and filter job history without needless lookups and copies (#338) (#403)
- **server:** add the events of a task one by one (#330)

## v0.20.1 — 2026-12-28

### Bug Fixes
- **server:** let an upgrade that starts the new container first end (#400) (#401)

### Performance
- **server:** forget requests whose changes are saved (#330)
- **server:** let the clusters take turns in the database writer (#330)

## v0.20.0 — 2026-12-28

### Features
- **server:** create many tasks in one request and let jobs take turns (#334) (#378)
- **server:** metrics for the operator, a readiness check and logs with levels (#323) (#377)
- delete the files of finished work before the retention ends (#309) (#380)
- let a task ask for free disk (#308) (#376)
- **server:** support TLS for PostgreSQL (#355)
- **agent:** limit what a module keeps in its output directory (#354)
- **server:** limit open connections and close idle ones (#348)
- **agent:** limit the processes of a container (#352)
- **server:** show the request key, command and machines of each job (#293) (#300)

### Bug Fixes
- **agent:** make process cleanup at the end of a task reliable (#394)
- **server:** keep the running attempts across a restart and a lost answer (#326) (#372)
- **server:** do not pile commands without a reservation on a machine that is almost full (#295) (#381)
- **server:** keep task numbers, accept a repeated result and save refused rows again (#335) (#371)
- **agent:** report all the processors of a phone and its usage right after it joins (#294) (#382)
- **agent:** keep the files of the tasks out of a temporary folder in memory (#358) (#374)
- **agent:** take only the tasks that fit in the free memory and keep their leases (#356) (#373)
- **agent:** limit the log of a command and stream files from the disk (#321) (#345)
- **agent:** delete the files that a container made, or tell where they stay (#320) (#344)
- **agent:** offer remote installation only where the agent can install (#361) (#365)
- **desktop:** no slow work under the session lock, time limits and cached assets (#328) (#363)
- **server:** limit the changes that wait for the database (#349)
- **agent:** end commands and delete the work folder on Ctrl-C and SIGTERM (#319) (#342)
- **server:** limit the project files that are sent at the same time (#350)
- **server:** limit the recovery emails that are sent at the same time (#351)
- **server:** count each request before its key is looked up (#346)
- **agent:** find every process of a command to slow it down and end it (#353)
- **server:** name the machine of a running task in the job status (#292) (#340)
- **server:** give each cluster its own share of remembered signatures (#347)
- **server:** keep the machine and time of a cancelled task (#305) (#339)
- **agent:** report the disk that holds the work folder (#302)
- **agent:** take no more work while memory is short (#295) (#303)
- **agent:** shorten the path of the dependency cache (#288) (#301)

### Performance
- **server:** read large files from the database when they are asked for (#338) (#390)
- **server:** give each cluster its own lock (#337) (#388)
- **core:** find jobs by status and application without a walk over all (#338) (#389)
- **agent:** keep the files of projects after a restart and limit all caches together (#331) (#383)
- **agent:** use less when idle and register before a slow tool scan (#332) (#379)
- **server:** let the shards of a stage share their variables (#338) (#384)
- **server:** do heavy work outside the state lock (#337) (#375)
- **server:** fewer statements for each task and the missing indexes (#330) (#370)
- **agent:** spread the retries, limit each heartbeat and share the connections (#327) (#367)
- **server:** find by index and act on events instead of scans and polls (#324, #325) (#364)
- **cli:** back off while waiting, survive a lost connection and send files in parallel (#329) (#343)
- **sdk:** small polls, one upload for each module and safe repeats (#322) (#341)
- **server:** prepare each statement once and send a batch without waiting for each answer (#279) (#286)
- **server:** do not wake idle nodes when no task waits (#280) (#312)
- **server:** count storage and node loads without walking every task (#278) (#297)
- read job status without its tasks while waiting (#271) (#306)
- compress large bodies between clients and server (#270) (#304)

### Refactoring
- **core:** count the limits of the server without the state lock (#337) (#387)

### Docs
- name a private channel to report vulnerabilities (#386)
- publish the speed-up measured on two machines (#31) (#311)

### Tests
- give each server of the transfer tests its own node file (#366)
- start Docker before the test that follows it (#357)
- **e2e:** fail a stalled installation early and print its log (#298) (#299)

### Build
- publish a smaller image that only runs the server (#333) (#392)
- smaller release, one toolchain, arm64 image and a small machine profile (#333) (#368)

### CI
- repeatable benchmarks, and shorter release and end-to-end jobs (#336) (#369)
- cache Rust builds, bound the Docker cache and cancel superseded runs (#285)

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
