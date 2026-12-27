mod common;

use std::time::{Duration, Instant};

use common::{admin, agent, database, enroll, finish, report, spec, start, status, submit, Server};
use synapse_protocol::{Attempt, Client, NewTask};
use synapse_server::Limits;

fn limits(retry_delay: u64) -> Limits {
    Limits {
        retry_delay: Duration::from_secs(retry_delay),
        ..Limits::default()
    }
}

fn exhaust(worker: &Client, id: &str) {
    for _ in 0..3 {
        let assignment = worker.next(id).unwrap().unwrap();

        report(worker, id, &assignment, false).unwrap();
    }
}

#[test]
fn a_failed_task_waits_before_the_next_attempt() {
    let base = start(limits(4));
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    submit(&owner, "job", b"payload");

    let first = worker.next(&id).unwrap().unwrap();
    let failed = Instant::now();

    report(&worker, &id, &first, false).unwrap();

    let info = &owner.job("job").unwrap().tasks[0];

    assert_eq!(info.status, "pending");
    assert_eq!(info.outcome.as_deref(), Some("Trapped"));
    assert!((1..=5).contains(&info.retry_in_secs.unwrap()));

    let (urgent, _) = submit(&owner, "other", b"payload");

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, urgent);

    let second = worker.next(&id).unwrap().unwrap();

    assert_eq!((second.task_id, second.attempt_id), (first.task_id, 2));
    assert!(failed.elapsed() >= Duration::from_secs(2));
}

#[test]
fn a_quarantined_task_runs_again_only_when_its_admin_releases_it() {
    let base = start(limits(0));
    let owner = admin(&base);
    let stranger = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, _) = submit(&owner, "job", b"payload");

    assert_eq!(status(owner.release(task)), 409);

    exhaust(&worker, &id);

    let job = owner.job("job").unwrap();

    assert_eq!((job.failed, job.pending), (1, 0));
    assert!(job.tasks[0].quarantined);
    assert_eq!(owner.get_input(task, "in.txt").unwrap(), b"payload");
    assert_eq!(status(worker.release(task)), 403);
    assert_eq!(status(stranger.release(task)), 404);

    owner.release(task).unwrap();

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.attempt_id, 4);

    finish(&worker, &id, &assignment).unwrap();

    let job = owner.job("job").unwrap();

    assert_eq!(job.done, 1);
    assert!(!job.tasks[0].quarantined);
    assert_eq!(status(owner.release(task)), 409);
}

fn command(retries: Option<u32>) -> NewTask {
    NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        retries,
        ..spec("job", "")
    }
}

#[test]
fn a_command_runs_again_only_when_it_asks_for_retries() {
    let base = start(limits(0));
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    assert_eq!(status(owner.create_task(&command(Some(11)))), 422);

    let once = owner.create_task(&command(None)).unwrap().task_id;
    owner.ready(once).unwrap();

    report(&worker, &id, &worker.next(&id).unwrap().unwrap(), false).unwrap();

    let info = owner.job("job").unwrap().tasks.remove(0);

    assert_eq!((info.status.as_str(), info.attempts, info.quarantined), ("failed", 1, false));

    let twice = owner.create_task(&command(Some(1))).unwrap().task_id;
    owner.ready(twice).unwrap();

    for attempt in 1..=2 {
        let assignment = worker.next(&id).unwrap().unwrap();

        assert_eq!((assignment.task_id, assignment.attempt_id), (twice, attempt));

        report(&worker, &id, &assignment, false).unwrap();
    }

    let info = owner.job("job").unwrap().tasks.remove(1);

    assert_eq!((info.status.as_str(), info.attempts, info.quarantined), ("failed", 2, true));
}

#[test]
fn the_retries_of_a_command_survive_a_restart() {
    let database = database();

    let server = Server::start(database.clone(), limits(0));
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let task = owner.create_task(&command(Some(1))).unwrap().task_id;

    owner.ready(task).unwrap();
    worker.next(&id).unwrap().unwrap();
    server.kill();

    let server = Server::start(database, limits(0));
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());
    let id = enroll(&worker, "node");

    for attempt in 2..=3 {
        let assignment = worker.next(&id).unwrap().unwrap();

        assert_eq!((assignment.task_id, assignment.attempt_id), (task, attempt));

        report(&worker, &id, &assignment, false).unwrap();
    }

    assert!(owner.job("job").unwrap().tasks[0].quarantined);
    server.stop();
}

#[test]
fn the_count_of_lost_nodes_survives_a_restart() {
    let database = database();
    let mut server = Server::start(database.clone(), limits(0));
    let mut owner = admin(&server.base);
    let (mut worker, mut id) = agent(&server.base, &owner);
    let task = owner.create_task(&command(None)).unwrap().task_id;

    owner.ready(task).unwrap();

    for attempt in 1..=3 {
        assert_eq!(worker.next(&id).unwrap().unwrap().attempt_id, attempt);

        server.kill();
        server = Server::start(database.clone(), limits(0));
        owner = Client::new(&server.base, owner.token()).unwrap();
        worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());
        id = enroll(&worker, "node");
    }

    let info = &owner.job("job").unwrap().tasks[0];

    assert_eq!((info.status.as_str(), info.quarantined), ("failed", true));
    assert_eq!(info.outcome.as_deref(), Some("the server restarted while the task was running; set aside after 3 lost nodes"));

    owner.release(task).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().attempt_id, 4);

    server.stop();
}

#[test]
fn quarantine_and_waits_survive_a_restart() {
    let database = database();

    let server = Server::start(database.clone(), limits(0));
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let (stuck, sha) = submit(&owner, "stuck", b"payload");

    exhaust(&worker, &id);
    server.stop();

    let server = Server::start(database.clone(), limits(60));
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());
    let id = enroll(&worker, "node");

    assert!(owner.job("stuck").unwrap().tasks[0].quarantined);
    assert_eq!(owner.get_input(stuck, "in.txt").unwrap(), b"payload");

    owner.release(stuck).unwrap();

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.attempt_id, 4);
    assert_eq!(worker.get_module(&sha).unwrap(), b"payload");

    report(&worker, &id, &assignment, false).unwrap();
    server.stop();

    let server = Server::start(database, limits(60));
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let info = &owner.job("stuck").unwrap().tasks[0];

    assert_eq!((info.status.as_str(), info.attempts), ("pending", 4));
    assert!(info.retry_in_secs.unwrap() > 20);
    server.stop();
}

#[test]
fn a_task_keeps_its_events_and_says_what_a_node_lacks() {
    let base = start(limits(0));
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, _) = submit(&owner, "job", b"payload");

    exhaust(&worker, &id);
    owner.release(task).unwrap();

    let detail = owner.task(task).unwrap();
    let kinds: Vec<&str> = detail.events.iter().map(|event| event.kind.as_str()).collect();

    assert_eq!(kinds, ["queued", "started", "failed", "started", "failed", "started", "failed", "released"]);
    assert_eq!((detail.events[2].node.as_deref(), detail.events[2].detail.as_deref()), (Some("node"), Some("Trapped")));
    assert!(detail.nodes[0].lacks.is_empty());
    assert_eq!(status(worker.task(task)), 403);

    let gpu = owner
        .create_task(&NewTask {
            command: Some("true".into()),
            runs_on: vec!["gpu".into()],
            wait_for_node: true,
            input_names: Vec::new(),
            ..spec("labelled", "")
        })
        .unwrap()
        .task_id;

    owner.ready(gpu).unwrap();

    let waiting = owner.task(gpu).unwrap();

    assert_eq!(waiting.nodes[0].node, "node");
    assert!(waiting.nodes[0].lacks.contains(&"the label gpu".to_string()));
}

#[test]
fn an_output_counts_only_for_its_own_attempt() {
    let base = start(limits(0));
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (task, _) = submit(&owner, "job", b"payload");
    let attempt = |number| Attempt {
        agent_id: id.clone(),
        id: number,
    };
    let send = |attempt: Option<Attempt>| status(worker.put_output(task, attempt.as_ref(), "out.txt", b"x".to_vec()));

    let first = worker.next(&id).unwrap().unwrap();

    assert_eq!(send(Some(attempt(1))), 200);

    report(&worker, &id, &first, false).unwrap();
    worker.next(&id).unwrap().unwrap();

    assert_eq!(send(Some(attempt(1))), 409);
    assert_eq!(
        send(Some(Attempt {
            agent_id: "a-9".into(),
            id: 2
        })),
        409
    );
    assert_eq!(send(Some(attempt(2))), 200);
    assert_eq!(send(None), 200);
}
