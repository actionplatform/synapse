mod common;

use common::{admin, joined, machine, node, reason, sized, start, status};
use synapse_protocol::{cluster, Client, Hours, NewTask, NodeLimits, RegisterRequest, Usage};
use synapse_server::Limits;

fn big(name: &str) -> RegisterRequest {
    RegisterRequest {
        cpus: 8,
        memory_mb: 8192,
        ..machine(name)
    }
}

fn key(owner: &Client) -> String {
    owner.nodes().unwrap()[0].key.clone()
}

fn queue(owner: &Client, memory_mb: u64) -> u64 {
    let task = owner.create_task(&sized(owner, "job", memory_mb)).unwrap().task_id;

    owner.ready(task).unwrap();

    task
}

fn hours(from: u16, to: u16) -> NodeLimits {
    NodeLimits {
        hours: Some(Hours { from, to }),
        ..NodeLimits::default()
    }
}

fn idle(worker: &Client, id: &str) -> bool {
    worker.next(id).unwrap().is_none()
}

#[test]
fn a_limited_node_takes_no_more_than_its_share() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = joined(&base, &owner, &big("big"));
    let limits = NodeLimits {
        cpu_millis: Some(2000),
        memory_mb: Some(1024),
        ..NodeLimits::default()
    };

    owner.limit(&key(&owner), &limits).unwrap();

    assert_eq!(owner.nodes().unwrap()[0].limits, limits);
    assert!(reason(owner.create_task(&sized(&owner, "job", 2048))).contains("memory"));
    assert!(reason(owner.create_task(&NewTask {
        cpu_millis: 3000,
        ..sized(&owner, "job", 1)
    }))
    .contains("CPUs"));

    queue(&owner, 600);
    let heavy = queue(&owner, 600);
    queue(&owner, 1);
    let last = queue(&owner, 1);

    assert!(worker.next(&id).unwrap().is_some());
    assert_ne!(worker.next(&id).unwrap().unwrap().task_id, heavy);
    assert!(idle(&worker, &id));

    owner.limit(&key(&owner), &NodeLimits::default()).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, heavy);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, last);
}

#[test]
fn a_node_takes_tasks_only_in_its_hours() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = joined(&base, &owner, &big("big"));
    let minute = (synapse_protocol::identity::now() / 60 % 1440) as u16;
    let at = |ahead: u16| (minute + ahead) % 1440;

    let task = queue(&owner, 1);

    owner.limit(&key(&owner), &hours(at(120), at(240))).unwrap();
    assert!(idle(&worker, &id));

    owner.limit(&key(&owner), &hours(at(1320), at(120))).unwrap();
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, task);
}

#[test]
fn a_running_agent_learns_its_limits_and_keeps_them_when_it_joins_again() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = joined(&base, &owner, &big("big"));

    assert!(worker.report_usage(&id, &Usage::default()).unwrap().limits.is_empty());

    owner.limit(&key(&owner), &hours(480, 1080)).unwrap();

    assert_eq!(worker.report_usage(&id, &Usage::default()).unwrap().limits, hours(480, 1080));

    worker.leave(&id).unwrap();

    assert_eq!(worker.register(&big("big")).unwrap().limits, hours(480, 1080));
    assert_eq!(owner.nodes().unwrap()[0].limits, hours(480, 1080));
}

#[test]
fn only_the_owner_sets_limits_that_make_sense() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, _) = joined(&base, &owner, &big("big"));
    let stranger = admin(&base);
    let newcomer = node(&base, &cluster::join_token(owner.token()));
    let key = key(&owner);

    assert_eq!(status(owner.limit(&key, &hours(60, 60))), 400);
    assert_eq!(status(stranger.limit(&key, &hours(0, 60))), 404);
    assert!([401, 403].contains(&status(worker.limit(&key, &hours(0, 60)))));
    assert!([401, 403].contains(&status(newcomer.limit(&key, &hours(0, 60)))));
    assert!(owner.nodes().unwrap()[0].limits.is_empty());
}
