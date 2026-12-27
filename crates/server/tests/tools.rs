mod common;

use common::{admin, database, joined, machine, reason, sized, status, Server};
use synapse_protocol::application::NewApplication;
use synapse_protocol::tools::{InstallReport, InstallState, Tool};
use synapse_protocol::{Client, NewTask, NodeInfo, Usage};
use synapse_server::Limits;

fn tool(name: &str) -> Tool {
    Tool {
        name: name.into(),
        version: "1.0".into(),
    }
}

fn builds(owner: &Client, tools: &[&str]) -> NewTask {
    NewTask {
        requires: tools.iter().map(|name| name.to_string()).collect(),
        wait_for_node: true,
        ..sized(owner, "build", 1)
    }
}

fn node(owner: &Client) -> NodeInfo {
    owner.nodes().unwrap().remove(0)
}

#[test]
fn a_task_goes_only_to_a_machine_with_its_tools() {
    let server = Server::start(Default::default(), Limits::default());
    let owner = admin(&server.base);
    let mut bare = machine("bare");
    let mut equipped = machine("equipped");

    bare.device = None;
    equipped.tools = vec![tool("go")];

    let (first, first_id) = joined(&server.base, &owner, &bare);
    let now = NewTask {
        wait_for_node: false,
        ..builds(&owner, &["go"])
    };

    assert!(reason(owner.create_task(&now)).contains("the tool go is missing"));
    assert_eq!(status(owner.create_task(&builds(&owner, &["nothing"]))), 422);

    let (second, second_id) = joined(&server.base, &owner, &equipped);
    let task = owner.create_task(&builds(&owner, &["go"])).unwrap().task_id;

    owner.ready(task).unwrap();

    assert!(first.next(&first_id).unwrap().is_none());
    assert_eq!(second.next(&second_id).unwrap().unwrap().task_id, task);
    server.stop();
}

#[test]
fn an_installation_is_ordered_reported_and_kept() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let mut open = machine("open");

    open.remote_install = true;

    let (worker, id) = joined(&server.base, &owner, &open);
    let key = node(&owner).key;

    assert_eq!(node(&owner).installable.iter().filter(|name| *name == "go").count(), 1);
    assert_eq!(status(worker.install(&key, "go")), 403);

    let application = NewApplication {
        name: "ci".into(),
        rules: Default::default(),
    };
    let key_of_application = owner.create_application(&application).unwrap().key;
    let application = Client::new(&server.base, &key_of_application).unwrap();

    assert_eq!(status(application.install(&key, "go")), 403);
    assert_eq!(status(owner.install(&key, "rm -rf")), 422);
    owner.install(&key, "go").unwrap();
    assert!(node(&application).installs.is_empty());
    assert_eq!(status(owner.install(&key, "git")), 409);

    let order = worker.report_usage(&id, &Usage::default()).unwrap().install.unwrap();

    assert_eq!(order.tool, "go");

    let report = InstallReport {
        id: order.id,
        state: InstallState::Succeeded,
        log: "done".into(),
    };

    worker.report_install(&id, &report).unwrap();
    assert!(worker.report_usage(&id, &Usage::default()).unwrap().install.is_none());
    server.stop();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());

    worker.register(&open).unwrap();

    let install = node(&owner).installs.remove(0);

    assert_eq!(install.state, InstallState::Succeeded);
    assert_eq!(install.log, "done");
    assert!(install.requested_by.starts_with("the "));
    server.stop();
}

#[test]
fn a_machine_that_forbids_remote_installation_is_left_alone() {
    let server = Server::start(Default::default(), Limits::default());
    let owner = admin(&server.base);

    joined(&server.base, &owner, &machine("closed"));

    let key = node(&owner).key;

    assert!(reason(owner.install(&key, "go")).contains("does not allow"));
    assert!(node(&owner).installs.is_empty());
    server.stop();
}
