# Tutorial: first cluster

A server, one agent and a first command. All on one computer, then on two.

## What you need

- Linux, macOS or Windows.
- About 10 minutes. A download needs no compiler; building from source takes several minutes more.

## 1. Get the `synapse` program

The files are in the [releases](https://github.com/synapseclouddev/synapse/releases) tagged `client/vX.Y.Z`.

**Linux** (use `synapse-linux-aarch64.tar.gz` on ARM). The files need glibc 2.35 or newer, as in Ubuntu 22.04:

```bash
VERSION=0.18.2
curl -LO https://github.com/synapseclouddev/synapse/releases/download/client/v$VERSION/synapse-linux-x86_64.tar.gz
tar -xzf synapse-linux-x86_64.tar.gz
sudo install synapse /usr/local/bin/
synapse --version
```

**macOS** (use `synapse-macos-x86_64.tar.gz` on an Intel Mac):

```bash
VERSION=0.18.2
curl -LO https://github.com/synapseclouddev/synapse/releases/download/client/v$VERSION/synapse-macos-aarch64.tar.gz
tar -xzf synapse-macos-aarch64.tar.gz
sudo install synapse /usr/local/bin/
synapse --version
```

**Windows:** download `synapse-windows-x86_64.zip`, extract it, and run the commands below in PowerShell from that folder as `.\synapse.exe`. Keep `busybox.exe` beside `synapse.exe`.

**From source**, on any system, with [Rust](https://rustup.rs) 1.98 or newer:

```bash
cargo install --locked --git https://github.com/synapseclouddev/synapse synapse-cli
```

## 2. Start the server

```bash
synapse server --bind 127.0.0.1:7878
```

Leave it running. `127.0.0.1` accepts only this computer. The state goes to `~/.synapse/synapse.db`.

## 3. Create your cluster

In a second terminal:

```bash
synapse token --email you@example.com
```

Type a password of 12 characters or more. The command prints:

```text
admin token  syn_admin_...
join token   syn_join_...
```

Save both in a password manager. The **admin** token controls the cluster and is shown once. The **join** token only adds machines.

```bash
export SYNAPSE_TOKEN=syn_admin_...
```

In PowerShell: `$env:SYNAPSE_TOKEN = "syn_admin_..."`.

## 4. Start an agent

In a third terminal:

```bash
synapse agent --server http://127.0.0.1:7878 --token syn_join_...
```

It prints `registered as a-1`.

## 5. Run a command

In the second terminal:

```bash
synapse nodes
synapse run uname -a
```

`nodes` shows one machine, `online`. `run` sends the command, waits and prints its output. On Windows the command runs in BusyBox, so `uname -a` works there too.

## 6. Let another computer join

Stop the server with Ctrl+C and start it on all interfaces:

```bash
synapse server --bind 0.0.0.0:7878
```

The connection is **not encrypted**. Do this only on a network you trust or over a VPN. Open TCP `7878` in the [firewall](deployment.md#network-requirements) of the server, then continue with [Add machines](tutorial-add-machines.md).

## Without a server of your own

Create a cluster at [app.synapsecloud.dev](https://app.synapsecloud.dev) with an email and a password, then choose **Nodes > Add a machine** and run the command it shows on each computer. Its server is `https://server.synapsecloud.dev`. The operator of that server can read what it holds.
