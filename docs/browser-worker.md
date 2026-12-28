# Browser worker

A browser can join a cluster from a web page and run small WebAssembly tasks while the page is open. There is nothing to install. The page is part of the server.

## Joining

1. Get the join token with `synapse join-token --token "$ADMIN"`.
2. Open `http://SERVER_ADDRESS:7878/join` in the browser that will work.
3. Paste the join token, choose what to share and press **Join the cluster**.

To fill in the token, open `http://SERVER_ADDRESS:7878/join#syn_join_...`. The part after `#` never reaches the server, and the page removes it from the address bar. Nothing runs until someone presses the button.

| Setting | Meaning |
|---|---|
| Name | How the node appears in `synapse nodes` |
| Tasks at once | Each task has its own Web Worker. The default is 1 and the maximum is the number of cores |
| Memory to share | The server sends tasks while their memory limits add up to no more than this. The default is 512 MB, enough for one task with the default limit. Phones often close a page that uses more |

The node appears with the system `browser`, the architecture `wasm32` and the label `browser`.

## When it works

- The page takes tasks only while it is open **and visible**. In a hidden tab it finishes what is running and takes nothing new.
- Closing the page or pressing **Leave** stops the running tasks and takes the browser out of the cluster, so the server gives them to another node at once. If the request does not arrive, that happens after about 60 seconds.
- One browser is one node. When another tab joins the cluster, the tab before stops.
- If the connection drops, the page tries again by itself.
- The browser keeps the files of the page and asks only whether they changed.

## Rules

The browser is a node like any other:

- It creates an Ed25519 key and signs every request. The key stays in the storage of the browser.
- It uses the join token only. The page refuses the admin token.
- `synapse revoke` shuts it out.
- It never runs shell commands or containers.
- It gets only tasks that fit in the memory it shares. A cluster of browsers refuses a larger task when it is submitted, so lower `--memory-mb` in `synapse submit`.

## Limits of a task

| Limit | In the browser |
|---|---|
| Memory | `memory_mb`. The page only gets tasks that fit in the memory it shares. The page rewrites the maximum memory of the module before it runs |
| Files | The inputs and outputs live in memory, and may take as much again as the memory limit |
| Time | `timeout_secs`. The page ends the Web Worker, so a task in an endless loop stops too |
| Fuel | Not counted. `fuel_used` is always 0 and a task never ends with `OutOfFuel` |

The page provides WASI preview 1 with the same `/in` and `/out` as the native agent. Links, sockets and signals are not available. The worker that runs a task is served with a policy that blocks network access.

## Requirements

A current Chrome, Edge, Firefox or Safari. HTTPS is not required, although without it the join token can be read on the network. A proxy in front of the server must send `/join`, `/worker/` and `/v1/` to it.
