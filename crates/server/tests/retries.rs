mod common;

use std::time::{Duration, Instant};

use common::{admin, agent, database, enroll, finish, report, start, status, submit, Server};
use synapse_protocol::Client;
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

#[test]
fn quarantine_and_waits_survive_a_restart() {
    let Some(database) = database() else {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");
        return;
    };

    let server = Server::start(Some(database.clone()), limits(0));
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let (stuck, sha) = submit(&owner, "stuck", b"payload");

    exhaust(&worker, &id);
    server.stop();

    let server = Server::start(Some(database.clone()), limits(60));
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

    let server = Server::start(Some(database), limits(60));
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let info = &owner.job("stuck").unwrap().tasks[0];

    assert_eq!((info.status.as_str(), info.attempts), ("pending", 4));
    assert!(info.retry_in_secs.unwrap() > 20);
    server.stop();
}
