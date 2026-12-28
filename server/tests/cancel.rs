mod common;

use std::thread;
use std::time::Duration;

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, finish, report, start, status, submit, Server, BEAT};
use synapse_server::Limits;

#[test]
fn a_cancelled_command_is_killed_with_its_children() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let machine = Machine::start(&base, &owner);
    let marker = machine.dir.join("late");
    let path = marker.display().to_string().replace('\\', "/");

    send(&owner, &shell("long", &format!("(sleep 14; echo late > '{path}') & sleep 60")));
    let running = wait(&owner, "long", |info| info.running == 1);

    assert!(running.tasks[0].agent.is_some());

    owner.cancel_job("long").unwrap();

    let info = wait(&owner, "long", ended);

    assert_eq!((info.failed, info.tasks[0].outcome.as_deref()), (1, Some("cancelled")));
    assert!(info.tasks[0].agent.is_some());
    assert!(info.tasks[0].elapsed_ms.is_some());

    thread::sleep(Duration::from_secs(16));

    assert!(!marker.exists());

    send(&owner, &shell("next", "true"));

    assert_eq!(wait(&owner, "next", ended).done, 1);
}

#[test]
fn a_cancelled_task_never_starts_and_its_late_result_is_refused() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    submit(&owner, "job", b"first");
    submit(&owner, "job", b"second");

    let assignment = worker.next(&id).unwrap().unwrap();

    owner.cancel_job("job").unwrap();

    assert_eq!(status(worker.heartbeat(assignment.task_id, &id, assignment.attempt_id, BEAT)), 409);
    assert_eq!(status(finish(&worker, &id, &assignment)), 409);
    let info = owner.job("job").unwrap();
    let ran = info.tasks.iter().filter(|task| task.agent.as_deref() == Some("node") && task.elapsed_ms.is_some());
    let waited = info.tasks.iter().filter(|task| task.agent.is_none() && task.elapsed_ms.is_none());

    assert_eq!((info.failed, ran.count(), waited.count()), (2, 1, 1));
}

#[test]
fn only_the_owner_cancels_and_only_an_open_job() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let (worker, id) = agent(&base, &owner);

    submit(&owner, "job", b"payload");

    assert_eq!(status(owner.cancel_job("other")), 404);
    assert_eq!(status(stranger.cancel_job("job")), 404);
    assert_eq!(status(worker.cancel_job("job")), 403);

    let assignment = worker.next(&id).unwrap().unwrap();

    report(&worker, &id, &assignment, true).unwrap();

    assert_eq!(status(owner.cancel_job("job")), 409);
}

#[test]
fn a_cancelled_job_stays_cancelled_after_a_restart() {
    let storage = common::database();
    let server = Server::start(storage.clone(), Limits::default());
    let owner = admin(&server.base);

    submit(&owner, "job", b"payload");
    owner.cancel_job("job").unwrap();
    server.stop();

    let server = Server::start(storage, Limits::default());
    let owner = synapse_protocol::Client::new(&server.base, owner.token()).unwrap();

    assert_eq!(owner.job("job").unwrap().tasks[0].outcome.as_deref(), Some("cancelled"));

    server.stop();
}
