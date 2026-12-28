mod common;

use std::time::Duration;

use common::{admin, agent, credentials, enroll, finish, node, report, spec, start, status, submit, BEAT};
use reqwest::blocking::Client as Http;
use synapse_protocol::{cluster, identity, Client, NewTask, RegisterRequest};
use synapse_server::Limits;

fn poll(base: &str, client: &Client, id: &str) -> u16 {
    let target = format!("/v1/tasks/next?agent_id={id}&wait=0");
    let key = client.identity().unwrap();
    let cluster = cluster::id(client.token());
    let time = identity::now();
    let nonce = identity::create_nonce();

    let message = identity::message(&identity::Request {
        host: base.trim_start_matches("http://"),
        cluster: &cluster,
        method: "GET",
        target: &target,
        time,
        nonce: &nonce,
        digest: &identity::digest(b""),
    });

    Http::new()
        .get(format!("{base}{target}"))
        .header("x-synapse-cluster", cluster)
        .header("x-synapse-key", key.public_key())
        .header("x-synapse-time", time)
        .header("x-synapse-nonce", nonce)
        .header("x-synapse-signature", key.sign(&message))
        .send()
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn a_cluster_runs_a_task_end_to_end() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, sha) = submit(&owner, "job", b"payload");

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.task_id, task);
    assert_eq!(worker.get_module(&sha).unwrap(), b"payload");
    assert_eq!(worker.get_input(task, "in.txt").unwrap(), b"payload");

    worker.heartbeat(task, &id, assignment.attempt_id, BEAT).unwrap();
    worker.put_output(task, None, "out.txt", b"result".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    let job = owner.job("job").unwrap();

    assert_eq!(job.done, 1);
    assert_eq!(job.tasks[0].agent.as_deref(), Some("node"));
    assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"result");
    assert_eq!(owner.cluster().unwrap().join_token, cluster::join_token(owner.token()));
}

#[test]
fn an_admin_sees_nothing_of_another_cluster() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, sha) = submit(&owner, "job", b"secret");

    let assignment = worker.next(&id).unwrap().unwrap();
    worker.put_output(task, None, "out.txt", b"result".to_vec()).unwrap();

    assert!(stranger.nodes().unwrap().is_empty());
    assert_eq!(stranger.job("job").unwrap().total, 0);
    assert_eq!(status(stranger.get_module(&sha)), 404);
    assert_eq!(status(stranger.create_task(&spec("job", &sha))), 422);
    assert_eq!(status(stranger.revoke(&worker.identity().unwrap().public_key())), 404);

    for guess in 0..5 {
        assert_eq!(status(stranger.get_input(guess, "in.txt")), 404);
        assert_eq!(status(stranger.get_output(guess, "out.txt")), 404);
        assert_eq!(status(stranger.put_input(guess, "in.txt", b"x".to_vec())), 404);
        assert_eq!(status(stranger.ready(guess)), 404);
    }

    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(status(stranger.get_output(task, "out.txt")), 404);
    assert_eq!(owner.job("job").unwrap().total, 1);
}

#[test]
fn the_same_task_number_holds_different_data_in_each_cluster() {
    let base = start(Limits::default());
    let one = admin(&base);
    let two = admin(&base);

    let (first, _) = submit(&one, "job", b"one");
    let (second, _) = submit(&two, "job", b"two");

    assert_eq!(first, second);
    assert_eq!(one.get_input(first, "in.txt").unwrap(), b"one");
    assert_eq!(two.get_input(second, "in.txt").unwrap(), b"two");
}

#[test]
fn an_agent_cannot_reach_another_cluster() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (intruder, intruder_id) = agent(&base, &other);
    let (task, sha) = submit(&owner, "job", b"secret");

    assert_eq!(id, intruder_id);
    assert_eq!(poll(&base, &intruder, &intruder_id), 204);

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(status(intruder.get_module(&sha)), 404);
    assert_eq!(status(intruder.get_input(task, "in.txt")), 404);
    assert_eq!(status(intruder.put_output(task, None, "out.txt", b"x".to_vec())), 404);
    assert_eq!(status(intruder.heartbeat(task, &intruder_id, 1, BEAT)), 404);
    assert_eq!(status(finish(&intruder, &intruder_id, &assignment)), 404);

    let forged = Client::new(&base, worker.token()).unwrap().with_identity(intruder.identity().unwrap());

    assert_eq!(status(forged.get_input(task, "in.txt")), 401);
    assert_eq!(status(forged.put_output(task, None, "out.txt", b"x".to_vec())), 401);
    assert_eq!(poll(&base, &forged, &id), 401);
}

#[test]
fn an_agent_only_touches_the_tasks_it_holds() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (neighbour, neighbour_id) = agent(&base, &owner);
    let (task, sha) = submit(&owner, "job", b"secret");

    assert_eq!(status(worker.get_input(task, "in.txt")), 404);
    assert_eq!(status(worker.get_module(&sha)), 404);
    assert_eq!(status(worker.put_output(task, None, "out.txt", b"x".to_vec())), 409);

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(status(neighbour.get_input(task, "in.txt")), 404);
    assert_eq!(status(neighbour.get_module(&sha)), 404);
    assert_eq!(status(neighbour.put_output(task, None, "out.txt", b"x".to_vec())), 409);
    assert_eq!(status(finish(&neighbour, &neighbour_id, &assignment)), 409);
    assert_eq!(status(finish(&neighbour, &id, &assignment)), 403);
    assert_eq!(poll(&base, &neighbour, &id), 404);

    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(status(worker.put_output(task, None, "late.txt", b"x".to_vec())), 409);
    assert!(finish(&worker, &id, &assignment).is_ok());
    assert_eq!(status(report(&worker, &id, &assignment, false)), 409);
    assert_eq!(status(finish(&neighbour, &id, &assignment)), 403);
}

#[test]
fn a_join_token_does_not_administer() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, _) = submit(&owner, "job", b"secret");
    let bearer = Client::new(&base, worker.token()).unwrap();

    assert_eq!(status(bearer.nodes()), 401);
    assert_eq!(status(worker.nodes()), 403);
    assert_eq!(status(worker.create_task(&spec("job", ""))), 403);
    assert_eq!(status(worker.revoke("a")), 403);
    assert_eq!(status(worker.cluster()), 403);
    assert_eq!(status(worker.drain("a")), 403);
    assert_eq!(status(worker.create_cluster(&credentials("join@example.com"))), 403);
    assert_eq!(status(bearer.create_cluster(&credentials("join@example.com"))), 401);
    assert_eq!(status(bearer.cluster()), 401);
    assert_eq!(status(bearer.create_task(&spec("job", ""))), 401);
    assert_eq!(status(bearer.workflows()), 401);

    worker.next(&id).unwrap().unwrap();
    worker.put_output(task, None, "out.txt", b"x".to_vec()).unwrap();

    assert_eq!(status(worker.get_output(task, "out.txt")), 403);
    assert_eq!(status(owner.put_output(task, None, "out.txt", b"x".to_vec())), 403);
}

#[test]
fn a_revoked_node_loses_access_only_to_that_cluster() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let identity = worker.identity().unwrap();
    let elsewhere = Client::new(&base, &cluster::join_token(other.token())).unwrap().with_identity(identity.clone());
    let elsewhere_id = enroll(&elsewhere, "node");

    let (task, _) = submit(&owner, "job", b"secret");
    worker.next(&id).unwrap().unwrap();
    owner.revoke(&identity.public_key()[..12]).unwrap();

    assert_eq!(status(worker.get_input(task, "in.txt")), 401);
    assert_eq!(poll(&base, &worker, &id), 401);
    assert_eq!(owner.job("job").unwrap().pending, 1);
    assert_eq!(poll(&base, &elsewhere, &elsewhere_id), 204);

    let upper = Http::new()
        .get(format!("{base}/v1/tasks/next?agent_id={id}&wait=0"))
        .header("x-synapse-cluster", cluster::id(worker.token()))
        .header("x-synapse-key", identity.public_key().to_uppercase())
        .send()
        .unwrap();

    assert_eq!(upper.status(), 401);
}

#[test]
fn weak_and_missing_tokens_are_refused() {
    let base = start(Limits::default());

    for token in ["", "my-secret", &"a".repeat(64)] {
        assert_eq!(status(Client::new(&base, token).unwrap().nodes()), 401, "{token:?}");
    }

    assert_eq!(Http::new().get(format!("{base}/v1/jobs")).send().unwrap().status(), 401);
    assert_eq!(Http::new().get(&base).send().unwrap().status(), 200);
}

#[test]
fn storage_and_request_limits_protect_the_other_clusters() {
    let base = start(Limits {
        upload_bytes: 100_000,
        cluster_bytes: 150_000,
        total_bytes: 250_000,
        ..Limits::default()
    });
    let greedy = admin(&base);
    let other = admin(&base);

    assert_eq!(status(greedy.put_module(vec![0; 100_001])), 413);

    greedy.put_module(vec![1; 90_000]).unwrap();

    assert_eq!(status(greedy.put_module(vec![2; 90_000])), 507);

    other.put_module(vec![3; 90_000]).unwrap();

    assert_eq!(status(admin(&base).put_module(vec![4; 90_000])), 507);

    let long = NewTask {
        command: Some("x".repeat(2 << 20)),
        ..spec("job", "")
    };

    assert_eq!(status(other.create_task(&long)), 413);
}

#[test]
fn counts_are_limited_per_cluster_and_in_total() {
    let base = start(Limits {
        cluster_nodes: 1,
        total_nodes: 2,
        cluster_jobs: 2,
        cluster_tasks: 3,
        total_tasks: 5,
        ..Limits::default()
    });
    let one = admin(&base);
    let two = admin(&base);
    let three = admin(&base);

    let command = |job: &str| NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        ..spec(job, "")
    };
    let join = |owner: &Client| {
        node(&base, &cluster::join_token(owner.token())).register(&RegisterRequest {
            name: "n".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            cpus: 1,
            memory_mb: 1,
            shell: true,
            ..RegisterRequest::default()
        })
    };

    assert_eq!(status(join(&one)), 200);
    assert_eq!(status(join(&one)), 429);
    assert_eq!(status(join(&two)), 200);
    assert_eq!(status(join(&three)), 429);

    assert_eq!(status(one.create_task(&command("a"))), 200);
    assert_eq!(status(one.create_task(&command("b"))), 200);
    assert_eq!(status(one.create_task(&command("c"))), 429);
    assert_eq!(status(one.create_task(&command("a"))), 200);
    assert_eq!(status(one.create_task(&command("a"))), 429);
    assert_eq!(status(two.create_task(&command("a"))), 200);
    assert_eq!(status(two.create_task(&command("a"))), 200);
    assert_eq!(status(two.create_task(&command("a"))), 429);
}

#[test]
fn finished_jobs_expire() {
    let base = start(Limits {
        retention: Duration::from_secs(1),
        ..Limits::default()
    });
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, _) = submit(&owner, "job", b"secret");

    let assignment = worker.next(&id).unwrap().unwrap();
    worker.put_output(task, None, "out.txt", b"x".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    std::thread::sleep(Duration::from_secs(4));

    assert_eq!(owner.job("job").unwrap().total, 0);
    assert_eq!(owner.cluster().unwrap().storage_bytes, 0);
}

#[test]
fn a_file_keeps_a_name_with_the_marks_of_an_address() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let names = ["re#port.txt", "re?port.txt", "100%.txt", "a%20b.txt", "a b+c.txt", "ação.txt"];
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;

    let task = owner
        .create_task(&NewTask {
            input_names: names.map(String::from).to_vec(),
            ..spec("job #1?", &sha)
        })
        .unwrap()
        .task_id;

    for name in names {
        owner.put_input(task, name, name.into()).unwrap();
    }

    owner.ready(task).unwrap();

    let assignment = worker.next(&id).unwrap().unwrap();

    for name in names {
        assert_eq!(worker.get_input(task, name).unwrap(), name.as_bytes());

        worker.put_output(task, None, name, name.into()).unwrap();
    }

    finish(&worker, &id, &assignment).unwrap();

    let mut sent = names.to_vec();
    sent.sort();

    assert_eq!(owner.job("job #1?").unwrap().tasks[0].outputs, sent);

    for name in names {
        assert_eq!(owner.get_output(task, name).unwrap(), name.as_bytes());
    }
}
