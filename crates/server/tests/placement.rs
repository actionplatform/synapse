mod common;

use common::{admin, agent, database, enroll, finish, machine, node, spec, start, status, Server};
use synapse_protocol::{cluster, Client, LimitsSpec, NewTask, RegisterRequest};
use synapse_server::Limits;

fn joined(base: &str, owner: &Client, machine: &RegisterRequest) -> (Client, String) {
    let client = node(base, &cluster::join_token(owner.token()));
    let id = client.register(machine).unwrap().agent_id;

    (client, id)
}

fn sized(owner: &Client, job: &str, memory_mb: u64) -> NewTask {
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;

    NewTask {
        input_names: Vec::new(),
        limits: LimitsSpec {
            memory_mb,
            fuel: 1,
            timeout_secs: 1,
        },
        ..spec(job, &sha)
    }
}

fn queue(owner: &Client, task: &NewTask) -> u64 {
    let id = owner.create_task(task).unwrap().task_id;

    owner.ready(id).unwrap();

    id
}

fn reason(result: anyhow::Result<impl Sized>) -> String {
    format!("{:#}", result.err().expect("a refusal"))
}

#[test]
fn a_task_goes_only_to_a_node_with_enough_memory() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (small, small_id) = agent(&base, &owner);
    let big = RegisterRequest {
        memory_mb: 8192,
        ..machine("big")
    };
    let (big, big_id) = joined(&base, &owner, &big);

    let heavy = queue(&owner, &sized(&owner, "job", 4096));
    let light = queue(&owner, &sized(&owner, "job", 512));

    assert_eq!(small.next(&small_id).unwrap().unwrap().task_id, light);
    assert_eq!(big.next(&big_id).unwrap().unwrap().task_id, heavy);
}

#[test]
fn running_tasks_reserve_the_memory_of_their_node() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    let first = queue(&owner, &sized(&owner, "job", 700));
    let second = queue(&owner, &sized(&owner, "job", 700));
    let third = queue(&owner, &sized(&owner, "job", 300));

    let running = worker.next(&id).unwrap().unwrap();

    assert_eq!(running.task_id, first);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, third);

    finish(&worker, &id, &running).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, second);
}

#[test]
fn a_task_that_no_node_can_run_is_refused() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let heavy = sized(&owner, "job", 4096);

    assert_eq!(status(owner.create_task(&heavy)), 200);

    agent(&base, &owner);

    assert_eq!(status(owner.create_task(&heavy)), 422);
    assert!(reason(owner.create_task(&heavy)).contains("memory"));

    let labelled = NewTask {
        runs_on: vec!["gpu".into()],
        ..sized(&owner, "job", 1)
    };

    assert!(reason(owner.create_task(&labelled)).contains("labels"));

    let waiting = NewTask {
        wait_for_node: true,
        ..heavy.clone()
    };

    assert_eq!(status(owner.create_task(&waiting)), 200);
    assert_eq!(owner.job("job").unwrap().total, 2);

    let sha = stranger.put_module(b"module".to_vec()).unwrap().sha;

    assert_eq!(status(stranger.create_task(&NewTask { module_sha: sha, ..heavy })), 200);
}

#[test]
fn the_memory_of_one_node_must_hold_the_task_together_with_its_labels() {
    let base = start(Limits::default());
    let owner = admin(&base);

    joined(
        &base,
        &owner,
        &RegisterRequest {
            memory_mb: 8192,
            ..machine("big")
        },
    );
    joined(
        &base,
        &owner,
        &RegisterRequest {
            labels: vec!["gpu".into()],
            ..machine("gpu")
        },
    );

    let task = NewTask {
        runs_on: vec!["gpu".into()],
        ..sized(&owner, "job", 4096)
    };

    assert!(reason(owner.create_task(&task)).contains("memory"));
}

#[test]
fn a_restarted_server_waits_for_its_nodes_to_come_back() {
    let Some(database) = database() else {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");
        return;
    };

    let server = Server::start(Some(database.clone()), Limits::default());
    let owner = admin(&server.base);
    let (worker, _) = agent(&server.base, &owner);
    let heavy = sized(&owner, "job", 4096);

    assert_eq!(status(owner.create_task(&heavy)), 422);
    server.stop();

    let server = Server::start(Some(database), Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());

    enroll(&worker, "node");

    assert_eq!(status(owner.create_task(&heavy)), 200);
    server.stop();
}
