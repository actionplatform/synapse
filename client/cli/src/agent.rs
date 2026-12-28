use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::Args;
use synapse_agent::Control;

use crate::Connection;

#[derive(Args)]
pub struct AgentArgs {
    #[command(flatten)]
    connection: Connection,

    #[arg(long)]
    name: Option<String>,

    #[arg(long)]
    concurrency: Option<usize>,

    /// Memory offered to tasks. Never more than the machine has
    #[arg(long)]
    memory_mb: Option<u64>,

    /// Refuse the commands that name no container image
    #[arg(long, env = "SYNAPSE_CONTAINERS_ONLY")]
    containers_only: bool,

    #[arg(long = "allow-shell", hide = true)]
    _allow_shell: bool,

    #[arg(long = "label")]
    labels: Vec<String>,

    /// Refuse the jobs that do not tolerate this name. `on-battery` counts only while the machine is not plugged in
    #[arg(long = "taint")]
    taints: Vec<String>,

    #[arg(long)]
    key_file: Option<PathBuf>,

    /// Folder for the files of the running tasks. The default is the temporary folder of the system or, when that is
    /// in memory, a folder beside the node key
    #[arg(long, env = "SYNAPSE_WORK_DIR")]
    work_dir: Option<PathBuf>,

    /// Do not let the owner of the cluster install tools on this machine
    #[arg(long, env = "SYNAPSE_NO_REMOTE_INSTALL")]
    no_remote_install: bool,

    /// Name of this device. Two agents of one device are one node, and the last to join stays. The default is the
    /// identifier the system gave to the machine
    #[arg(long)]
    device: Option<String>,
}

pub fn run(args: AgentArgs) -> Result<()> {
    let AgentArgs {
        connection,
        name,
        concurrency,
        memory_mb,
        containers_only,
        _allow_shell: _,
        labels,
        taints,
        key_file,
        work_dir,
        no_remote_install,
        device,
    } = args;

    let control = control(device, !no_remote_install);

    synapse_agent::stop_on_signal(control.clone())?;

    synapse_agent::run(synapse_agent::Config {
        server: connection.server,
        token: connection.token,
        name,
        concurrency,
        memory_mb,
        wasm_only: false,
        containers_only,
        labels,
        taints,
        key_file,
        work_dir,
        control,
    })
    .inspect_err(|error| synapse_telemetry::failed("agent", error.as_ref()))
}

fn control(device: Option<String>, remote_install: bool) -> Arc<Control> {
    let control = Arc::new(Control::default());
    control.set_remote_install(remote_install);

    if let Some(device) = device {
        control.set_device(device);
    }

    control
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use crate::Cli;

    #[test]
    fn agent_still_accepts_the_removed_allow_shell_argument() {
        let line = ["synapse", "agent", "--server", "http://127.0.0.1:7878", "--token", "t"];

        assert!(Cli::try_parse_from(line).is_ok());
        assert!(Cli::try_parse_from(line.iter().chain(&["--allow-shell"])).is_ok());
    }

    #[test]
    fn allow_shell_is_hidden_from_the_help() {
        let mut command = <Cli as clap::CommandFactory>::command();
        let help = command.find_subcommand_mut("agent").unwrap().render_long_help().to_string();

        assert!(!help.contains("allow-shell"));
    }
}
