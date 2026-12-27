# Desktop app

An app for macOS, Linux and Windows that shows the web dashboard and does one of two jobs, chosen on the first screen:

| Mode | What it does |
|---|---|
| **Run a server** | Starts a Synapse server on port 7878 of this machine and opens the dashboard on its cluster |
| **Join a cluster** | Connects this machine to a server as an agent, with the address and a token |

The app remembers the choice and starts it again when it opens. **Disconnect** in the menu, or the button on **This machine**, stops it and shows the first screen. Closing the window also stops the server or the agent.

## Run a server

The app creates the admin token of the cluster and keeps it, so the same cluster comes back after a disconnection. **This machine** copies it for the command line.

Only this machine reaches the server unless you select **Let other machines on this network join**. The connection is not encrypted, so use it on a network you trust. **Nodes > Add a machine** shows the command for the other machines. **This machine** shows the address of each local network this machine is on. VPN and virtual interfaces are not listed.

The jobs, their results and the nodes that joined are kept in a SQLite file and come back when the app opens again. A task that was running when you closed the app counts as a lost attempt: see [Server restarts](scheduling-and-reliability.md#server-restarts).

## Join a cluster

| Token | What you see |
|---|---|
| Join token | The state of the connection and the tasks this machine ran |
| Admin token | The same, and the nodes, jobs, run and workflows screens of the cluster |

The machine gets the label `desktop` and runs WebAssembly, shell and Docker tasks, so GitHub Actions and Jenkins pipelines work on it. There is no switch to turn shell tasks off.

Pipelines of the cluster run on this computer with your user's permissions and no sandbox. Join only clusters you trust.

Docker tasks need Docker to be running when the app joins, and the machine then also gets the label `docker`. On macOS and Linux the app also looks for programs in `/usr/local/bin` and `/opt/homebrew/bin`. On Windows, shell tasks need `sh.exe` (from Git for Windows) on the `PATH`, or `busybox.exe` beside the app.

## What is stored

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/io.actionplatform.synapse` |
| Linux | `~/.local/share/io.actionplatform.synapse` |
| Windows | `%APPDATA%\io.actionplatform.synapse` |

`settings.json` has the mode, the address and the tokens, `node.key` is the private key of the node, and `synapse.db` is the state of the local server: node keys, jobs, commands, inputs and results. On macOS and Linux only your user can read these files. On Windows they have the permissions of your profile folder. Leaving a cluster deletes its token.

This `synapse.db` is not the one of `synapse server` on the command line, which is `~/.synapse/synapse.db`.

The tokens are not in the system keychain and are not encrypted on the disk.

## How it works

The window loads the dashboard from a server inside the app that listens on a random port of `127.0.0.1`. That server forwards `/v1` to the cluster. The calls that start, stop or read the session need a key that is new each time the app opens and that only the window has.

## Building

It needs Rust, Node.js 22 and the [system libraries of Tauri](https://tauri.app/start/prerequisites/).

```sh
cd apps/dashboard && npm ci && npm run build:desktop
cd ../desktop && cargo test
npm ci && npm run build
```

The installers are in `apps/desktop/target/release/bundle`. The **Desktop** workflow builds them for the three systems and keeps them as artifacts. They are not signed, so macOS and Windows show a warning when you open them.
