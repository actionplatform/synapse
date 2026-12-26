mod common;

use common::{admin, agent, database, enroll, finish, report, spec, start, status, submit, Server};
use synapse_protocol::{Client, NewTask, NodeInfo};
use synapse_server::Limits;

type Node = (Client, String);

fn trio(base: &str, owner: &Client) -> [Node; 3] {
    [agent(base, owner), agent(base, owner), agent(base, owner)]
}

fn checked(owner: &Client, job: &str) -> u64 {
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;
    let spec = NewTask {
        input_names: Vec::new(),
        validate: true,
        ..spec(job, &sha)
    };
    let task = owner.create_task(&spec).unwrap().task_id;

    owner.ready(task).unwrap();

    task
}

fn run((client, id): &Node, output: &[u8]) -> u64 {
    let assignment = client.next(id).unwrap().unwrap();

    client.put_output(assignment.task_id, "out.txt", output.to_vec()).unwrap();
    finish(client, id, &assignment).unwrap();

    assignment.task_id
}

fn info(owner: &Client, (client, _): &Node) -> NodeInfo {
    let key = client.identity().unwrap().public_key();

    owner.nodes().unwrap().into_iter().find(|node| key.starts_with(&node.key)).unwrap()
}

fn record(owner: &Client, node: &Node) -> (u64, u64) {
    info(owner, node).reputation.first().map_or((0, 0), |module| (module.valid, module.invalid))
}

#[test]
fn two_equal_results_from_different_nodes_finish_a_task() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let [one, two, three] = trio(&base, &owner);
    let task = checked(&owner, "job");

    run(&one, b"good");

    let job = owner.job("job").unwrap();

    assert_eq!((job.pending, job.done), (1, 0));
    assert_eq!(job.tasks[0].results, 1);
    assert!(job.tasks[0].outputs.is_empty());
    assert_eq!(status(owner.get_output(task, "out.txt")), 404);

    let (other, _) = submit(&owner, "other", b"payload");

    assert_eq!(one.0.next(&one.1).unwrap().unwrap().task_id, other);

    run(&two, b"good");

    let job = owner.job("job").unwrap();

    assert_eq!(job.done, 1);
    assert!(job.tasks[0].validated);
    assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"good");
    assert_eq!(record(&owner, &one), (1, 0));
    assert_eq!(record(&owner, &two), (1, 0));
    assert_eq!(record(&owner, &three), (0, 0));
}

#[test]
fn a_third_node_exposes_the_wrong_one() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let nodes = trio(&base, &owner);

    for wrong in 0..3 {
        let task = checked(&owner, &format!("job-{wrong}"));

        for (index, node) in nodes.iter().enumerate() {
            let done = owner.job(&format!("job-{wrong}")).unwrap().done == 1;

            if !done {
                run(node, if index == wrong { b"bad" } else { b"good" });
            }
        }

        assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"good", "{wrong}");
    }

    assert_eq!(record(&owner, &nodes[0]), (2, 1));
    assert_eq!(record(&owner, &nodes[1]), (1, 1));
    assert_eq!(record(&owner, &nodes[2]), (2, 0));
}

#[test]
fn a_different_file_name_is_a_different_result() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let [one, two, _] = trio(&base, &owner);
    let task = checked(&owner, "job");

    run(&one, b"good");

    let assignment = two.0.next(&two.1).unwrap().unwrap();

    two.0.put_output(task, "out.txt", b"good".to_vec()).unwrap();
    two.0.put_output(task, "extra.txt", b"more".to_vec()).unwrap();
    finish(&two.0, &two.1, &assignment).unwrap();

    assert_eq!(owner.job("job").unwrap().pending, 1);
}

#[test]
fn three_different_results_go_to_quarantine_and_accuse_nobody() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let nodes = trio(&base, &owner);
    let task = checked(&owner, "job");

    for (index, node) in nodes.iter().enumerate() {
        run(node, &[index as u8]);
    }

    let job = owner.job("job").unwrap();

    assert_eq!(job.failed, 1);
    assert!(job.tasks[0].quarantined && !job.tasks[0].validated);
    assert_eq!(record(&owner, &nodes[2]), (0, 0));

    owner.release(task).unwrap();
    run(&nodes[0], b"good");
    run(&nodes[1], b"good");

    assert_eq!(owner.job("job").unwrap().done, 1);
}

#[test]
fn a_failed_attempt_is_not_a_result() {
    let base = start(Limits {
        retry_delay: std::time::Duration::ZERO,
        ..Limits::default()
    });
    let owner = admin(&base);
    let [one, two, _] = trio(&base, &owner);

    checked(&owner, "job");
    run(&one, b"good");

    for _ in 0..2 {
        let assignment = two.0.next(&two.1).unwrap().unwrap();

        report(&two.0, &two.1, &assignment, false).unwrap();
    }

    run(&two, b"good");

    assert_eq!(owner.job("job").unwrap().done, 1);
}

#[test]
fn a_trusted_node_works_alone_until_it_is_wrong() {
    let base = start(Limits {
        cluster_jobs: 2000,
        ..Limits::default()
    });
    let owner = admin(&base);
    let [one, two, three] = trio(&base, &owner);

    for number in 0..10 {
        checked(&owner, &format!("warm-{number}"));
        run(&one, b"good");
        run(&two, b"good");
    }

    assert_eq!(record(&owner, &one), (10, 0));

    let mut alone = 0;

    for number in 0..200 {
        let job = format!("job-{number}");

        checked(&owner, &job);
        run(&one, b"good");

        if owner.job(&job).unwrap().done == 1 {
            assert!(!owner.job(&job).unwrap().tasks[0].validated);
            alone += 1;
        } else {
            run(&two, b"good");
        }
    }

    assert!((150..200).contains(&alone), "{alone}");

    for number in 0.. {
        let job = format!("cheat-{number}");

        checked(&owner, &job);
        run(&one, b"bad");

        if owner.job(&job).unwrap().done == 0 {
            run(&two, b"good");
            run(&three, b"good");

            break;
        }
    }

    assert_eq!(record(&owner, &one), (0, 1));

    checked(&owner, "after");
    run(&one, b"good");

    assert_eq!(owner.job("after").unwrap().pending, 1);
}

#[test]
fn validation_needs_two_machines_and_a_module() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, _) = agent(&base, &owner);

    enroll(&worker, "same machine");

    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;
    let module = NewTask {
        validate: true,
        ..spec("job", &sha)
    };
    let command = NewTask {
        command: Some("true".into()),
        ..module.clone()
    };

    assert_eq!(status(owner.create_task(&module)), 422);
    assert_eq!(status(owner.create_task(&command)), 422);

    agent(&base, &owner);

    assert_eq!(status(owner.create_task(&module)), 200);
    assert_eq!(status(owner.create_task(&command)), 422);
}

#[test]
fn a_revoked_node_loses_its_vote_and_its_record() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let [one, two, three] = trio(&base, &owner);
    let task = checked(&owner, "job");

    run(&one, b"bad");
    owner.revoke(&one.0.identity().unwrap().public_key()).unwrap();

    assert_eq!(owner.job("job").unwrap().tasks[0].results, 0);

    run(&two, b"good");
    run(&three, b"good");

    assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"good");
    assert_eq!(record(&owner, &two), (1, 0));
}

#[test]
fn votes_and_reputation_survive_a_restart() {
    let Some(database) = database() else {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");
        return;
    };

    let server = Server::start(Some(database.clone()), Limits::default());
    let owner = admin(&server.base);
    let stranger = admin(&server.base);
    let nodes = trio(&server.base, &owner);

    checked(&owner, "first");
    run(&nodes[0], b"bad");
    run(&nodes[1], b"good");
    run(&nodes[2], b"good");

    let task = checked(&owner, "second");
    run(&nodes[1], b"good");
    server.stop();

    let server = Server::start(Some(database), Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let stranger = Client::new(&server.base, stranger.token()).unwrap();
    let nodes = nodes.map(|(client, _)| {
        let client = Client::new(&server.base, client.token()).unwrap().with_identity(client.identity().unwrap());
        let id = enroll(&client, "node");

        (client, id)
    });

    assert_eq!(record(&owner, &nodes[0]), (0, 1));
    assert_eq!(record(&owner, &nodes[1]), (1, 0));
    assert!(stranger.nodes().unwrap().is_empty());
    assert_eq!(owner.job("second").unwrap().tasks[0].results, 1);

    let (other, _) = submit(&owner, "other", b"payload");

    assert_eq!(nodes[1].0.next(&nodes[1].1).unwrap().unwrap().task_id, other);

    run(&nodes[2], b"good");

    assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"good");
    assert_eq!(record(&owner, &nodes[1]), (2, 0));
    server.stop();
}
