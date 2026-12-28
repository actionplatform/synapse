mod common;

use std::thread;
use std::time::{Duration, Instant};

use common::{admin, agent, finish, start, status, submit};
use reqwest::blocking::Client as Http;
use serde_json::Value;
use synapse_protocol::{Assignment, Client, NewTask};
use synapse_server::Limits;

fn command(owner: &Client) -> u64 {
    let (_, sha) = submit(owner, "setup", b"payload");
    let spec = NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        ..common::spec("job", &sha)
    };
    let task = owner.create_task(&spec).unwrap().task_id;

    owner.ready(task).unwrap();

    task
}

#[test]
fn only_the_lease_holder_writes_and_only_the_cluster_reads() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let task = command(&owner);
    let (worker, id) = agent(&base, &owner);
    let (other, other_id) = agent(&base, &owner);
    let (intruder, intruder_id) = agent(&base, &stranger);

    let assignment = std::iter::from_fn(|| worker.next(&id).unwrap()).find(|assignment| assignment.task_id == task).unwrap();
    let attempt = assignment.attempt_id;

    worker.append_log(task, &id, attempt, 0, b"first ".to_vec()).unwrap();
    worker.append_log(task, &id, attempt, 6, b"second".to_vec()).unwrap();

    assert_eq!(owner.get_log(task).unwrap(), b"first second");
    assert!(owner.job("job").unwrap().tasks[0].log);
    assert_eq!(status(stranger.get_log(task)), 404);
    assert_eq!(status(other.append_log(task, &other_id, attempt, 12, b"x".to_vec())), 409);
    assert_eq!(status(other.append_log(task, &id, attempt, 12, b"x".to_vec())), 403);
    assert_eq!(status(intruder.append_log(task, &intruder_id, attempt, 12, b"x".to_vec())), 404);
    assert_eq!(status(worker.append_log(task, &id, attempt + 1, 12, b"x".to_vec())), 409);
    assert_eq!(status(worker.get_log(task)), 403);

    worker.put_output(task, None, "output.log", b"the whole output".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(owner.get_log(task).unwrap(), b"the whole output");
    assert_eq!(status(worker.append_log(task, &id, attempt, 12, b"x".to_vec())), 409);
}

fn claim(worker: &Client, id: &str, task: u64) -> Assignment {
    std::iter::from_fn(|| worker.next(id).unwrap()).find(|assignment| assignment.task_id == task).unwrap()
}

fn read(base: &str, owner: &Client, task: u64, query: &str) -> (Value, Duration) {
    let started = Instant::now();
    let url = format!("{base}/v1/history/job/tasks/{task}/log?{query}");
    let chunk = Http::new().get(url).bearer_auth(owner.token()).send().unwrap().error_for_status().unwrap().json().unwrap();

    (chunk, started.elapsed())
}

#[test]
fn a_reader_gets_new_output_as_soon_as_it_arrives() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let task = command(&owner);
    let (worker, id) = agent(&base, &owner);
    let attempt = claim(&worker, &id, task).attempt_id;

    worker.append_log(task, &id, attempt, 0, b"first ".to_vec()).unwrap();

    thread::scope(|scope| {
        let reader = scope.spawn(|| read(&base, &owner, task, "after=6&wait=20"));

        thread::sleep(Duration::from_millis(700));
        assert!(!reader.is_finished());

        worker.append_log(task, &id, attempt, 6, b"second".to_vec()).unwrap();

        let sent = Instant::now();
        let (chunk, _) = reader.join().unwrap();

        assert!(sent.elapsed() < Duration::from_millis(500), "{:?}", sent.elapsed());
        assert_eq!((chunk["text"].as_str(), chunk["end"].as_u64()), (Some("first second"), Some(12)));
    });
}

#[test]
fn a_reader_is_not_held_without_a_reason() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let task = command(&owner);
    let queued = read(&base, &owner, task, "after=0&wait=20").1;
    let (worker, id) = agent(&base, &owner);
    let attempt = claim(&worker, &id, task).attempt_id;

    worker.append_log(task, &id, attempt, 0, b"first".to_vec()).unwrap();

    let slow = Duration::from_secs(5);

    assert!(queued < slow);

    for query in ["", "after=5", "wait=20", "after=2&wait=20", "after=9&wait=20", "after=5&before=5&wait=20"] {
        assert!(read(&base, &owner, task, query).1 < slow, "{query}");
    }

    let (chunk, waited) = read(&base, &owner, task, "after=5&wait=1");

    assert_eq!(chunk["end"], 5);
    assert!(waited >= Duration::from_secs(1) && waited < slow, "{waited:?}");
}

#[test]
fn the_end_of_the_task_frees_its_readers() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let task = command(&owner);
    let (worker, id) = agent(&base, &owner);
    let assignment = claim(&worker, &id, task);

    thread::scope(|scope| {
        let reader = scope.spawn(|| read(&base, &owner, task, "after=0&wait=20"));

        thread::sleep(Duration::from_millis(300));
        assert!(!reader.is_finished());

        finish(&worker, &id, &assignment).unwrap();

        let (chunk, waited) = reader.join().unwrap();

        assert_eq!(chunk["end"], 0);
        assert!(waited < Duration::from_secs(5), "{waited:?}");
    });
}
