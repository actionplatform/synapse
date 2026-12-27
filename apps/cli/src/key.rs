use anyhow::Result;
use clap::{Args, Subcommand};
use synapse_protocol::application::{NewApplication, Rules};
use synapse_protocol::Client;

use crate::{cpus, Connection};

#[derive(Args)]
pub struct Limits {
    /// Longest time limit of a task
    #[arg(long)]
    max_secs: Option<u64>,

    /// Most CPUs of a task, such as 0.5 or 2. A task that asks for none gets this
    #[arg(long, value_parser = cpus)]
    max_cpu: Option<u64>,

    /// Most memory of a task. A task that asks for none gets this
    #[arg(long)]
    max_memory_mb: Option<u64>,

    /// Tasks running at the same time
    #[arg(long)]
    max_tasks: Option<usize>,

    /// CPU time of all its tasks in one day, which starts at midnight UTC
    #[arg(long)]
    daily_cpu_secs: Option<u64>,

    /// Let it run commands outside a container, with the access of the user who runs the agent
    #[arg(long)]
    outside_containers: bool,
}

impl From<Limits> for Rules {
    fn from(limits: Limits) -> Self {
        Self {
            max_secs: limits.max_secs,
            max_cpu_millis: limits.max_cpu,
            max_memory_mb: limits.max_memory_mb,
            max_tasks: limits.max_tasks,
            daily_cpu_secs: limits.daily_cpu_secs,
            outside_containers: limits.outside_containers,
        }
    }
}

#[derive(Subcommand)]
pub enum Key {
    /// Create the key of an application and print it once
    Create {
        #[command(flatten)]
        connection: Connection,

        #[command(flatten)]
        limits: Limits,

        name: String,
    },
    /// List the applications, their limits and their use of today
    List {
        #[command(flatten)]
        connection: Connection,
    },
    /// Replace every limit of an application. A limit left out ends
    Limit {
        #[command(flatten)]
        connection: Connection,

        #[command(flatten)]
        limits: Limits,

        name: String,
    },
    /// End the key of an application and stop its open work
    Revoke {
        #[command(flatten)]
        connection: Connection,

        name: String,
    },
}

fn most(limit: Option<impl ToString>) -> String {
    limit.map_or("-".into(), |limit| limit.to_string())
}

fn list(client: &Client) -> Result<()> {
    println!(
        "{:<24} {:>5} {:>9} {:>8} {:>6} {:>8} {:>6} {:>9}  COMMANDS",
        "NAME", "RUN", "CPU TODAY", "DAY MAX", "TASKS", "SECONDS", "CPU", "RAM(MB)"
    );

    for application in client.applications()? {
        let rules = application.rules;
        let place = if rules.outside_containers { "anywhere" } else { "in containers" };

        println!(
            "{:<24} {:>5} {:>9} {:>8} {:>6} {:>8} {:>6} {:>9}  {place}",
            application.name,
            application.running,
            application.cpu_secs_today,
            most(rules.daily_cpu_secs),
            most(rules.max_tasks),
            most(rules.max_secs),
            most(rules.max_cpu_millis.map(|millis| millis as f64 / 1000.0)),
            most(rules.max_memory_mb),
        );
    }

    Ok(())
}

pub fn run(key: Key) -> Result<()> {
    let connect = |connection: Connection| Client::new(&connection.server, &connection.token);

    match key {
        Key::Create {
            connection,
            limits,
            name,
        } => {
            let created = connect(connection)?.create_application(&NewApplication {
                name,
                rules: limits.into(),
            })?;

            println!("{}", created.key);
            eprintln!("keep it now: the server does not show it again");
        }
        Key::List { connection } => list(&connect(connection)?)?,
        Key::Limit {
            connection,
            limits,
            name,
        } => {
            connect(connection)?.set_rules(&name, &limits.into())?;
            println!("changed the limits of {name}");
        }
        Key::Revoke { connection, name } => {
            connect(connection)?.revoke_application(&name)?;
            println!("revoked {name}");
        }
    }

    Ok(())
}
