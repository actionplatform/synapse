# Desktop app

An app for macOS, Linux and Windows that shows the web dashboard and does one of two jobs, chosen on the first screen:

| Mode | What it does |
|---|---|
| **Run a server** | Starts a Synapse server on port 7878 of this machine and opens the dashboard on its cluster |
| **Join a cluster** | Connects this machine to a server as an agent, with the address and a token |

The app remembers the choice and starts it again when it opens. **Disconnect** in the menu, or the button on **This machine**, stops it and shows the first screen. Closing the window also stops the server or the agent.

## Install

The [releases](https://github.com/synapseclouddev/synapse/releases) tagged `client/vX.Y.Z` carry the app. There are installers for Linux and Windows. The last release with macOS ones is `client/v0.16.0`. On macOS, [build the app](#building) for a newer version:

| System | File |
|---|---|
| Linux, x86_64 | `Synapse-Desktop-linux-x86_64.deb` or `Synapse-Desktop-linux-x86_64.AppImage` |
| Windows, x86_64 | `Synapse-Desktop-windows-x86_64-setup.exe` |

On Debian and Ubuntu take the `.deb`: it is much smaller than the AppImage, which carries its own libraries for other distributions.

They are not signed, so Windows shows a warning when you open them.

## Run a server

The first start asks for the email and the password of the owner, who can then sign in from other machines. The app also creates the admin token of the cluster and keeps it, so this machine asks for no password and the same cluster comes back after a disconnection. **This machine** copies it for the command line.

Only this machine reaches the server unless you select **Let other machines on this network join**. The connection is not encrypted, so use it on a network you trust. **Nodes > Add a machine** shows the command for the other machines. **This machine** shows the address of each local network this machine is on. VPN and virtual interfaces are not listed.

The jobs, their results and the nodes that joined are kept in a SQLite file and come back when the app opens again. A task that this machine was running when you closed the app runs again, and one on another machine goes on if the app opens again within about a minute: see [Server restarts](scheduling-and-reliability.md#server-restarts).

## Join a cluster

| Joined with | What you see |
|---|---|
| Join token | The state of the connection and the tasks this machine ran |
| Admin token, or **I own this cluster** with the email and password | The same, and the nodes, jobs, run and workflows screens of the cluster |

The machine gets the label `desktop` and runs WebAssembly, shell and Docker tasks, so GitHub Actions and Jenkins pipelines work on it. There is no switch to turn shell tasks off.

A session lasts 7 days. When it ends the screens of the cluster close, and the machine goes on working for the cluster.

To set a forgotten password of the server in the app, run `synapse reset-password --email EMAIL --key-file FOLDER/server-7878.key` with the folder below. A cluster created before owners existed keeps working, and **Account** gives it one.

Pipelines of the cluster run on this computer with your user's permissions and no sandbox. Join only clusters you trust.

Docker tasks need a running Docker engine. The app looks for it every 15 seconds, so the machine gets the label `docker` when Docker starts and loses it when Docker stops, without a restart and without joining again. A task that is running goes on. On Windows and Linux, **This machine** says when Docker is missing or stopped:

| System | Docker is missing | Docker is stopped |
|---|---|---|
| Windows | **Install Docker** opens a console that runs `winget install --exact --id Docker.DockerDesktop`, where you answer its questions and the ones of the installer. Restart the computer if Docker Desktop asks for it, then open it once and accept its terms | **Start Docker** opens Docker Desktop |
| Linux | A link to the [instructions of Docker](https://docs.docker.com/engine/install/): the packages differ between distributions and need root, so the app installs nothing | **Start Docker** runs `systemctl start`, for your user's service or else the system's, which asks for your password |

Nothing is installed or started before you confirm. On Linux, a user who is not in the `docker` group does not reach the engine even when it runs: add the user and log in again. On macOS and Linux the app also looks for programs in `/usr/local/bin` and `/opt/homebrew/bin`. On Windows the app ships `busybox.exe`, which runs the shell tasks.

## Tools and remote installation

The app reports the programs it finds, such as Go, Python and Node.js, and the owner of the cluster can send work only to the machines that have one. See [Tools](workflows.md#tools).

The owner can also ask this machine to install a missing tool. **Remote installation is allowed by default.** Turn it off on the join screen, or later on **This machine**, and the choice stays. It works on Windows and Linux with the limits of [`synapse install`](cli-reference.md#synapse-install-key-tool): on Windows the app does not need administrator rights, because without them it installs into the folder of the user.

## What is stored

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/dev.synapsecloud.synapse` |
| Linux | `~/.local/share/dev.synapsecloud.synapse` |
| Windows | `%APPDATA%\dev.synapsecloud.synapse` |

An installation that used `io.actionplatform.synapse` has its folder renamed on the first start, so the cluster and the settings stay.

`settings.json` has the mode, the address, the email of the owner, the tokens and the open session, never the password, `node.key` is the private key of the node, and `synapse.db` is the state of the local server: node keys, jobs, commands, inputs and results. On macOS and Linux only your user can read these files. On Windows they have the permissions of your profile folder. Leaving a cluster deletes its token and takes the machine out of the list of nodes. The machine keeps its place when it joins again.

This `synapse.db` is not the one of `synapse server` on the command line, which is `~/.synapse/synapse.db`.

The tokens are not in the system keychain and are not encrypted on the disk.

## Error reports

The app of an official release reports panics, and the stop of its agent or server, without your commands, files, tokens or anything that identifies you. Start it with `SYNAPSE_TELEMETRY=0` to turn this off. [What is sent](privacy.md)

## How it works

The window loads the dashboard from a server inside the app that listens on a random port of `127.0.0.1`. That server forwards `/v1` to the cluster, gives up after a minute on a server that does not answer a read, or after 15 minutes on an upload, and lets the window keep the dashboard files that have a hash in their name. The calls that start, stop or read the session need a key that is new each time the app opens and that only the window has.

## Building

It needs Rust, Node.js 22 and the [system libraries of Tauri](https://tauri.app/start/prerequisites/).

The window shows the dashboard of [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud), at the commit in `client/desktop/dashboard.ref`. Clone it into `synapse-cloud`, at the root of this repository:

```sh
git clone https://github.com/synapseclouddev/synapse-cloud
git -C synapse-cloud checkout "$(cat client/desktop/dashboard.ref)"
(cd synapse-cloud && npm ci && npm run build:desktop)

cd client/desktop
cargo test
npm ci && npm run build
```

The installers are in `client/desktop/target/release/bundle`. The **Desktop** workflow, started by hand, builds them for Linux and Windows and keeps them as artifacts of the run. Given a release version, it builds that version from the release tag and attaches them to the release, with their SHA-256 in `SHA256SUMS`.
