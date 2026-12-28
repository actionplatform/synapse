# Tutorial: self-host the server

A server that stays up, keeps its state and can be upgraded.

> The server has **no TLS of its own**. On a public or shared network put a proxy with TLS in front of it, or use a VPN. Whoever holds the admin token or the owner's password can run commands on every agent.

## Option A: binary with systemd

1. Install `synapse` as in [First cluster](tutorial-first-cluster.md#1-get-the-synapse-program).
2. Create a user for it: `sudo useradd --system --create-home synapse`.
3. Save as `/etc/systemd/system/synapse-server.service`:

   ```ini
   [Unit]
   Description=Synapse server
   After=network-online.target

   [Service]
   User=synapse
   ExecStart=/usr/local/bin/synapse server --bind 0.0.0.0:7878
   Restart=always
   RestartSec=5

   [Install]
   WantedBy=multi-user.target
   ```

4. Start it: `sudo systemctl enable --now synapse-server`.

The state is the SQLite file `~/.synapse/synapse.db` of that user.

## Option B: Docker

```bash
docker run -d --name synapse --restart unless-stopped -p 7878:7878 \
  -v synapse-data:/home/synapse/.synapse \
  -e SYNAPSE_STATE=/home/synapse/.synapse/synapse.db \
  ghcr.io/synapseclouddev/synapse:0.18.2
```

Without `SYNAPSE_STATE` the image keeps jobs and results in memory and loses them on a restart. The image is for `linux/amd64`.

## Create the cluster

```bash
curl http://SERVER:7878/
synapse token --server http://SERVER:7878 --email you@example.com
```

`curl` answers with the name and version of the server.

## Add TLS

Proxy the public name to port 7878 and pass the `Host` header through. Agents also use gRPC on the same port; a proxy that does not pass it still works over HTTP. See [Behind a proxy](deployment.md#behind-a-proxy). Then use the `https://` address everywhere.

## Back up and upgrade

- Back up: stop the server and copy `synapse.db`.
- Upgrade the **server first**, then the agents. Stop it, replace the binary or the image tag, start it. Running attempts are interrupted and run again.
- Agents do not update themselves.

## Before real use

Set up [password recovery](deployment.md#password-recovery), review the [limits](deployment.md#limits), read [Security](security.md) and run a small job. To keep the state in PostgreSQL, see [Deployment](deployment.md#keeping-the-state-in-postgresql). A web dashboard for your server is [synapse-cloud](https://github.com/synapseclouddev/synapse-cloud) with `SYNAPSE_API` set to its address.
