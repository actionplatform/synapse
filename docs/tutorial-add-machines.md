# Tutorial: add machines

Join Windows, Linux, macOS and Android machines to your cluster.

> Every agent runs shell commands without a sandbox. Add only machines where that is acceptable, and start the agent as a user with no more rights than the work needs.

## What you need

- The address of the server, such as `http://192.168.1.10:7878` or `https://server.synapsecloud.dev`.
- The join token (`syn_join_...`). `synapse join-token --token "$ADMIN"` prints it, and the dashboard shows the whole command under **Nodes > Add a machine**.

`localhost` means the machine itself. On another computer use the real address of the server.

## Windows

1. Download `Synapse-Setup.exe` from the [releases](https://github.com/synapseclouddev/synapse/releases) tagged `client/vX.Y.Z`. It is not signed, so Windows shows a warning.
2. Run it. Its screens are in Portuguese. Fill in:
   - **Endereço do servidor**: the server address.
   - **Join token**: the `syn_join_...` value.
   - **Nome deste nó**: the name of this machine.
   - **Iniciar junto com o Windows**: tick it to start the agent when you sign in.
3. Finish with **Iniciar o agente agora** ticked. A console window opens. Closing it stops the agent.

It installs into `%LOCALAPPDATA%\Synapse` without administrator rights. The Start menu has **Synapse Agent** to start it again.

## Linux

Install the program as in [First cluster](tutorial-first-cluster.md#1-get-the-synapse-program), then:

```bash
synapse agent --server http://192.168.1.10:7878 --token syn_join_... --name pi
```

To keep it running after a reboot, use the [systemd unit](deployment.md#running-as-a-long-lived-process). Synapse does not install a service by itself.

## macOS

Install the program as in [First cluster](tutorial-first-cluster.md#1-get-the-synapse-program), then run the same `synapse agent` command. Keep the terminal open, and keep the Mac from sleeping while it works.

If you downloaded the archive with a browser and macOS refuses to open `synapse`, remove the quarantine mark:

```bash
xattr -d com.apple.quarantine /usr/local/bin/synapse
```

## With the desktop app (Windows and Linux)

Choose **Join a cluster** and enter the address and the join token. See [Desktop app](desktop.md). There are no macOS installers since `client/v0.16.0`; on a Mac use the command line.

## Android

1. Download `Synapse-Android.apk` from the [synapse-mobile releases](https://github.com/synapseclouddev/synapse-mobile/releases) and open it on the phone.
2. In **Connection**, enter the server address and the join token. The app accepts only the join token.
3. Choose the rules in **Limits**. By default the phone works only while charging and on Wi-Fi.
4. In **Activity**, press **Start worker** and allow the app to ignore battery optimization.

The phone runs WebAssembly tasks. For shell commands also install `Synapse-Android-Linux.apk` **from the same release**. See [Android agent](android.md).

## Check and organise

```bash
synapse nodes --token "$ADMIN"
```

Each machine shows `online`, its system and the tools it found. Useful options of `synapse agent`:

| Option | Effect |
|---|---|
| `--label gpu` | Jobs can choose this machine with `runs-on: gpu` |
| `--concurrency 2` | At most 2 tasks at once. The default is the CPU count |
| `--memory-mb 8192` | Memory offered to tasks |
| `--containers-only` | Refuse commands that name no container image |
| `--no-remote-install` | The owner cannot install tools on this machine |

## Remove a machine

`synapse drain <key>` stops new work and lets the running tasks finish. `synapse revoke <key>` refuses the machine from now on; it can enroll again with a new key while it still has the join token. `<key>` is the `KEY` column of `synapse nodes`.
