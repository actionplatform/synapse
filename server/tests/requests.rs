mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::machine::{ended, shell, wait, Machine};
use common::{admin, agent, database, start, status, submit, Server, BEAT};
use synapse_protocol::workflow::{NewStage, NewWorkflow};
use synapse_protocol::{Client, NewJob, NewTask};
use synapse_server::{Limits, Storage, MIB};

fn keyed(job: &str, key: &str) -> NewTask {
    NewTask {
        request_key: Some(key.into()),
        ..shell(job, "echo once")
    }
}

#[test]
fn a_repeated_request_does_not_run_twice() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let _machine = Machine::start(&base, &owner);
    let _other_machine = Machine::start(&base, &other);

    let first = owner.create_task(&keyed("job", "key")).unwrap();
    let staged = owner.create_task(&keyed("job", "key")).unwrap();

    assert_eq!((first.repeated, staged.repeated, staged.task_id), (false, true, first.task_id));

    owner.ready(first.task_id).unwrap();
    assert_eq!(wait(&owner, "job", ended).done, 1);

    assert!(owner.create_task(&keyed("job", "key")).unwrap().repeated);
    assert_eq!(status(owner.ready(first.task_id)), 409);
    assert_eq!(owner.job("job").unwrap().total, 1);

    assert_eq!(status(owner.create_task(&keyed("another", "key"))), 409);
    assert_eq!(status(owner.create_task(&keyed("job", ""))), 422);
    assert_eq!(status(owner.create_task(&keyed("job", &"k".repeat(256)))), 422);

    assert!(!owner.create_task(&keyed("job", "key 2")).unwrap().repeated);
    assert!(!owner.create_task(&shell("job", "echo once")).unwrap().repeated);
    assert!(!other.create_task(&keyed("job", "key")).unwrap().repeated);
}

#[test]
fn many_tasks_are_created_and_queued_by_one_request() {
    let storage = database();
    let server = Server::start(storage.clone(), Limits::default());
    let owner = admin(&server.base);

    let job = NewJob {
        request_key: Some("key".into()),
        tasks: (1..=20).map(|part| shell("many", &format!("echo {part}"))).collect(),
    };
    let created = owner.create_job(&job).unwrap();

    assert_eq!((created.task_ids.len(), created.repeated), (20, false));

    server.stop();

    let server = Server::start(storage, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let again = owner.create_job(&job).unwrap();

    assert_eq!((&again.task_ids, again.repeated), (&created.task_ids, true));
    assert_eq!(
        status(owner.create_job(&NewJob {
            tasks: job.tasks[..5].to_vec(),
            ..job.clone()
        })),
        409
    );

    let _machine = Machine::start(&server.base, &owner);
    let info = wait(&owner, "many", ended);

    assert_eq!((info.done, info.total), (20, 20));
    assert_eq!(owner.get_log(created.task_ids[6]).unwrap(), b"7\n");
}

#[test]
#[ignore = "measures the time to submit many tasks"]
fn submit_time() {
    const DELAY: Duration = Duration::from_millis(20);

    let limits = Limits {
        cluster_tasks: 10_000,
        ..Limits::default()
    };
    let server = Server::start(database(), limits);
    let owner = admin(&server.base);
    let tasks =
        |job: &str, count: usize| -> Vec<NewTask> { (0..count).map(|part| shell(job, &format!("echo {part}"))).collect() };
    let started = Instant::now();

    for task in tasks("alone", 250) {
        sleep(DELAY);

        let id = owner.create_task(&task).unwrap().task_id;

        sleep(DELAY);
        owner.ready(id).unwrap();
    }

    println!("250 tasks, one in each request: {:?}", started.elapsed());

    let started = Instant::now();

    sleep(DELAY);

    let job = NewJob {
        request_key: None,
        tasks: tasks("together", 2000),
    };

    owner.create_job(&job).unwrap();
    println!("2000 tasks in one request: {:?}", started.elapsed());
    server.stop();
}

#[test]
#[ignore = "measures the heartbeats of a cluster while another one works"]
fn heartbeat_time() {
    const BEATS: usize = 1000;

    let limits = Limits {
        cluster_tasks: 1_000_000,
        total_tasks: 1_000_000,
        cluster_jobs: 1_000,
        cluster_bytes: 4096 * MIB,
        total_bytes: 4096 * MIB,
        address_requests: 1_000_000,
        cluster_requests: 1_000_000,
        ..Limits::default()
    };
    let server = Server::start(Storage::Memory, limits);
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);

    submit(&owner, "job", b"input");

    let assignment = worker.next(&id).unwrap().unwrap();

    let measure = |name: &str| {
        let mut times: Vec<Duration> = (0..BEATS)
            .map(|_| {
                let started = Instant::now();

                worker.heartbeat(assignment.task_id, &id, assignment.attempt_id, BEAT).unwrap();

                started.elapsed()
            })
            .collect();

        times.sort();

        println!(
            "heartbeat, {name}: median {:?}, p99 {:?}, slowest {:?}",
            times[BEATS / 2],
            times[BEATS * 99 / 100],
            times[BEATS - 1]
        );
    };

    measure("idle");

    let busy = admin(&server.base);
    let done = AtomicBool::new(false);

    std::thread::scope(|scope| {
        scope.spawn(|| {
            for number in 0..100 {
                if done.load(Ordering::Relaxed) {
                    break;
                }

                let job = format!("job-{number}");

                busy.create_job(&NewJob {
                    request_key: None,
                    tasks: (0..2000).map(|part| shell(&job, &format!("echo {part}"))).collect(),
                })
                .unwrap();
            }
        });

        measure("while another cluster creates jobs of 2000 tasks");
        done.store(true, Ordering::Relaxed);
    });

    server.stop();
}

#[test]
fn a_repeated_workflow_is_the_same_one() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _agent = agent(&base, &owner);

    let workflow = |command: &str| NewWorkflow {
        stages: vec![NewStage {
            name: "one".into(),
            command: command.into(),
            shards: 1,
            timeout_secs: 60,
            ..NewStage::default()
        }],
        request_key: Some("key".into()),
        application: None,
    };

    let first = owner.create_workflow(&workflow("true")).unwrap();
    let again = owner.create_workflow(&workflow("true")).unwrap();

    assert_eq!((first.repeated, again.repeated, &again.id), (false, true, &first.id));
    assert_eq!(status(owner.create_workflow(&workflow("false"))), 409);
}

#[test]
fn a_key_outlives_a_restart_of_the_server() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let _agent = agent(&server.base, &owner);
    let first = owner.create_task(&keyed("job", "key")).unwrap();
    let token = owner.token().to_string();

    server.stop();

    let server = Server::start(database.clone(), Limits::default());
    let owner = synapse_protocol::Client::new(&server.base, &token).unwrap();
    let again = owner.create_task(&keyed("job", "key")).unwrap();

    assert_eq!((again.repeated, again.task_id), (true, first.task_id));

    server.stop();
}
