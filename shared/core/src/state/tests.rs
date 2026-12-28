use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use http::StatusCode;
use synapse_protocol::application::NewApplication;
use synapse_protocol::project::{Project, ProjectFile, FILES_FEATURE};
use synapse_protocol::workflow::{NewStage, NewWorkflow};
use synapse_protocol::{Assignment, Completion, LimitsSpec, NewJob, NewTask, NodeLimits, RegisterRequest, Usage};
use tokio::sync::Notify;

use super::{Cluster, Store, Weighed};
use crate::accounts::digest;
use crate::jobs::{backoff, JobQuery, ReadyJob, Sender, Status, Task, LOG_NAME, MAX_LOSSES};
use crate::journal::Journal;
use crate::limits::Limits;
use crate::nodes::{spared, yields, Load, Rules, TRUSTED};
use crate::workflows::ReadyWorkflow;

const NODE: &str = "key";

fn store() -> Store {
    let mut store = Store::new(Limits::default(), Journal::default());

    store.put_module("c", "sha", Bytes::from_static(b"module")).unwrap();

    store
}

fn join(store: &mut Store, key: &str) -> String {
    let request = RegisterRequest {
        name: key.into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        cpus: 1,
        memory_mb: 1024,
        shell: true,
        ..RegisterRequest::default()
    };

    store.register("c", key, request, Rules::default()).unwrap().0
}

fn queue(store: &mut Store, command: Option<&str>) -> u64 {
    let spec = NewTask {
        job_id: "job".into(),
        module_sha: "sha".into(),
        args: Vec::new(),
        input_names: vec!["in".into()],
        limits: LimitsSpec {
            memory_mb: 1,
            fuel: 1,
            timeout_secs: 1,
        },
        command: command.map(String::from),
        ..NewTask::default()
    };
    let (id, _) = store.create_task("c", spec, 0).unwrap();
    let task = task(store, id);

    task.inputs.insert("in".into(), Bytes::from_static(b"input").into());
    task.set(Status::Pending);

    id
}

fn task(store: &mut Store, id: u64) -> &mut Task {
    store.get_mut("c").unwrap().tasks.get_mut(&id).unwrap()
}

fn claim(store: &mut Store, agent: &str) -> Option<Assignment> {
    store.get_mut("c").unwrap().claim(agent)
}

fn silence(store: &mut Store, id: u64, since: Duration) {
    let Status::Leased { expires, .. } = &mut task(store, id).status else {
        panic!("the task is not running");
    };

    *expires = Instant::now().checked_sub(since).unwrap();
    store.reap();
}

fn skip_wait(store: &mut Store, id: u64) {
    task(store, id).retry_at = None;
}

#[test]
#[ignore = "builds a million jobs"]
fn a_page_of_a_million_jobs_by_node() {
    let mut store = store();
    let cluster = store.get_mut("c").unwrap();

    for id in 1..=1_000_000 {
        let spec = NewTask {
            job_id: format!("job-{id:07}"),
            command: Some("true".into()),
            ..NewTask::default()
        };
        let mut task = Task::new(spec, 0);

        task.agent = Some("node".into());
        task.set(Status::Done);
        cluster.add_task(id, task);
    }

    for (name, node) in [("node with every job", "node"), ("node without a match", "nothing")] {
        let start = Instant::now();
        let found = cluster.job_page(&JobQuery {
            node: Some(node.into()),
            ..JobQuery::default()
        });

        println!("{name}: {} items, {:?}", found.items.len(), start.elapsed());
    }
}

#[test]
fn the_delay_doubles_and_stays_random_and_bounded() {
    let delay = Duration::from_secs(2);

    for (failures, full) in [(1, 2), (2, 4), (3, 8), (10, 60), (u32::MAX, 60)] {
        let full = Duration::from_secs(full);

        for _ in 0..50 {
            let wait = backoff(delay, failures);

            assert!(wait >= full / 2 && wait <= full, "{failures}: {wait:?}");
        }
    }

    assert_ne!(backoff(delay, 5), backoff(delay, 5));
    assert_eq!(backoff(Duration::ZERO, 3), Duration::ZERO);
}

#[test]
fn many_short_texts_count_as_the_memory_they_take() {
    let mut store = store();
    let id = queue(&mut store, None);
    let mut spec = task(&mut store, id).spec.clone();

    spec.args = vec!["a".into(); 250_000];
    store.limits.cluster_bytes = 10 << 20;

    assert_eq!(store.create_task("c", spec, 1 << 20).unwrap_err().0, StatusCode::INSUFFICIENT_STORAGE);
}

#[test]
fn a_silent_node_keeps_its_task_until_the_grace_window_ends() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let other = join(&mut store, "other");
    let id = queue(&mut store, None);

    claim(&mut store, &node).unwrap();
    silence(&mut store, id, Duration::from_secs(20));

    assert!(matches!(task(&mut store, id).status, Status::Leased { .. }));
    assert!(claim(&mut store, &other).is_none());

    silence(&mut store, id, Duration::from_secs(31));

    assert!(matches!(task(&mut store, id).status, Status::Pending));
    assert!(task(&mut store, id).waiting().is_some());
    assert!(claim(&mut store, &other).is_none());

    skip_wait(&mut store, id);

    assert_eq!(claim(&mut store, &other).unwrap().attempt_id, 2);
}

#[test]
fn a_task_that_loses_three_nodes_is_quarantined_until_released() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let id = queue(&mut store, None);

    for _ in 0..MAX_LOSSES {
        skip_wait(&mut store, id);
        claim(&mut store, &node).unwrap();
        silence(&mut store, id, Duration::from_secs(31));
    }

    let info = store.get("c").unwrap().job_info("job");

    assert_eq!((info.failed, info.tasks[0].quarantined), (1, true));
    assert!(!task(&mut store, id).inputs.is_empty());
    assert!(!store.get_mut("c").unwrap().drop_unused_module(Duration::ZERO));
    assert!(claim(&mut store, &node).is_none());

    assert!(store.get_mut("c").unwrap().free(id));
    assert!(!store.get_mut("c").unwrap().free(id));

    assert_eq!(claim(&mut store, &node).unwrap().attempt_id, 4);

    task(&mut store, id).fail(Duration::from_secs(2));

    assert!(task(&mut store, id).waiting().unwrap() <= Duration::from_secs(2));
    assert!(matches!(task(&mut store, id).status, Status::Pending));
}

#[test]
fn a_machine_that_is_almost_full_takes_commands_without_a_reservation_one_at_a_time() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let full = Usage {
        cpu_percent: Some(100.0),
        memory_used_mb: 100,
        memory_total_mb: 1024,
        slots: 8,
        ..Usage::default()
    };

    store.get_mut("c").unwrap().report_usage(Some(NODE), &node, full).unwrap();

    let ids: Vec<u64> = (0..3).map(|_| command(&mut store, "job", &[])).collect();

    assert_eq!(claim(&mut store, &node).unwrap().task_id, ids[0]);
    assert!(claim(&mut store, &node).is_none());
    assert!(store.get("c").unwrap().task_detail(ids[1]).unwrap().nodes[0].lacks[0].starts_with("a calmer machine"));

    let reserving = NewTask {
        job_id: "job".into(),
        command: Some("true".into()),
        cpu_millis: 500,
        ..NewTask::default()
    };
    let (id, _) = store.create_task("c", reserving, 0).unwrap();
    let cluster = store.get_mut("c").unwrap();

    cluster.send_task(id).unwrap();
    assert_eq!(cluster.claim(&node).unwrap().task_id, id);

    cluster.agents.get_mut(&node).unwrap().started = Instant::now().checked_sub(Duration::from_secs(31));
    assert_eq!(cluster.claim(&node).unwrap().task_id, ids[1]);
    assert!(cluster.claim(&node).is_none());

    let calm = Usage {
        cpu_percent: Some(50.0),
        memory_total_mb: 1024,
        slots: 8,
        ..Usage::default()
    };

    cluster.report_usage(Some(NODE), &node, calm).unwrap();
    assert_eq!(cluster.claim(&node).unwrap().task_id, ids[2]);
}

#[test]
fn a_running_task_tells_a_silent_node_from_a_slow_one() {
    let mut store = store();
    let nodes = [join(&mut store, NODE), join(&mut store, "other")];
    let id = queue(&mut store, Some("true"));
    let shown = |store: &mut Store| {
        let info = store.get_mut("c").unwrap().task_of("job", id).unwrap();

        (info.status, info.outcome.unwrap_or_default())
    };

    claim(&mut store, &nodes[0]).unwrap();
    assert_eq!(shown(&mut store), ("running".into(), String::new()));

    silence(&mut store, id, Duration::from_secs(1));
    assert!(shown(&mut store).1.starts_with("the node is silent"));

    store.get_mut("c").unwrap().expel(NODE, Duration::ZERO);
    assert_eq!(shown(&mut store), ("pending".into(), "node revoked".into()));

    claim(&mut store, &nodes[1]).unwrap();
    assert_eq!(shown(&mut store), ("running".into(), "the attempt before ended: node revoked".into()));
}

#[test]
fn a_command_that_loses_its_node_moves_to_another_and_still_fails_at_once() {
    let mut store = store();
    let nodes = [join(&mut store, NODE), join(&mut store, "other"), join(&mut store, "third")];
    let id = queue(&mut store, Some("true"));

    claim(&mut store, &nodes[0]).unwrap();
    store.get_mut("c").unwrap().expel(NODE, Duration::ZERO);

    assert!(matches!(task(&mut store, id).status, Status::Pending));
    assert_eq!(task(&mut store, id).outcome.as_deref(), Some("node revoked"));

    claim(&mut store, &nodes[1]).unwrap();
    silence(&mut store, id, Duration::from_secs(31));

    assert!(matches!(task(&mut store, id).status, Status::Pending));

    skip_wait(&mut store, id);

    assert_eq!(claim(&mut store, &nodes[2]).unwrap().attempt_id, 3);

    task(&mut store, id).fail(Duration::ZERO);

    assert!(matches!(task(&mut store, id).status, Status::Failed));
    assert!(!store.get_mut("c").unwrap().free(id));
    assert!(task(&mut store, id).inputs.is_empty());
}

#[test]
fn a_lost_node_does_not_use_the_retries_of_a_command() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let other = join(&mut store, "other");
    let id = queue(&mut store, Some("true"));

    task(&mut store, id).spec.retries = Some(1);
    task(&mut store, id).max_attempts = 2;

    claim(&mut store, &node).unwrap();
    silence(&mut store, id, Duration::from_secs(31));

    assert!(matches!(task(&mut store, id).status, Status::Pending));

    skip_wait(&mut store, id);

    assert_eq!(claim(&mut store, &other).unwrap().attempt_id, 2);

    task(&mut store, id).fail(Duration::ZERO);

    assert_eq!(claim(&mut store, &other).unwrap().attempt_id, 3);

    task(&mut store, id).fail(Duration::ZERO);

    assert!(task(&mut store, id).quarantined);
    assert!(store.get_mut("c").unwrap().free(id));
    assert_eq!((task(&mut store, id).max_attempts, task(&mut store, id).losses), (5, 0));
}

#[test]
fn a_node_that_joins_again_replaces_itself() {
    let mut store = store();
    let old = join(&mut store, NODE);
    let id = queue(&mut store, Some("true"));

    claim(&mut store, &old).unwrap();

    let cluster = store.get_mut("c").unwrap();
    let agent = cluster.agents.get_mut(&old).unwrap();

    agent.completed = 7;
    agent.request.device = Some("device".into());
    let rules = Rules {
        drained: true,
        limits: NodeLimits {
            cpu_millis: Some(500),
            ..NodeLimits::default()
        },
        installs: Vec::new(),
    };

    cluster.rule(NODE, &rules);

    let request = RegisterRequest {
        name: "renamed".into(),
        device: Some("device".into()),
        ..RegisterRequest::default()
    };
    let (new, kept) = store.register("c", "new key", request, Rules::default()).unwrap();
    let cluster = store.get("c").unwrap();

    assert_eq!(kept, rules);
    assert_eq!(cluster.agents.keys().collect::<Vec<_>>(), [&new]);
    assert_eq!((cluster.agents[&new].completed, &cluster.agents[&new].rules), (7, &rules));
    assert_eq!((cluster.missing(&old).0, cluster.missing("a-99").0), (StatusCode::CONFLICT, StatusCode::NOT_FOUND));
    assert!(matches!(task(&mut store, id).status, Status::Pending));
}

async fn woken(wake: &Notify) -> bool {
    tokio::time::timeout(Duration::ZERO, wake.notified()).await.is_ok()
}

async fn wakes(store: &mut Store, agent: &str, completed: bool) -> bool {
    let assignment = claim(store, agent).unwrap();
    let (ticket, wake) = store.get_mut("c").unwrap().sit(agent);

    let completion = Completion {
        agent_id: agent.into(),
        attempt_id: assignment.attempt_id,
        completed,
        outcome: "ended".into(),
        fuel_used: 0,
        elapsed_ms: 1,
    };

    store.complete("c", Some(NODE), assignment.task_id, &completion).unwrap();

    let woken = woken(&wake).await;

    store.get_mut("c").unwrap().stand(ticket);

    woken
}

#[tokio::test]
async fn a_completion_wakes_the_idle_nodes_only_when_a_task_waits() {
    let mut store = store();
    let node = join(&mut store, NODE);

    store.limits.retry_delay = Duration::ZERO;
    queue(&mut store, None);

    assert!(wakes(&mut store, &node, false).await);
    assert!(!wakes(&mut store, &node, true).await);

    queue(&mut store, None);
    queue(&mut store, None);

    assert!(wakes(&mut store, &node, true).await);
    assert!(!wakes(&mut store, &node, true).await);
}

fn command(store: &mut Store, job: &str, runs_on: &[&str]) -> u64 {
    let spec = NewTask {
        job_id: job.into(),
        command: Some("true".into()),
        runs_on: runs_on.iter().map(|label| label.to_string()).collect(),
        wait_for_node: true,
        ..NewTask::default()
    };

    let (id, _) = store.create_task("c", spec, 0).unwrap();

    store.get_mut("c").unwrap().send_task(id).unwrap();

    id
}

#[tokio::test]
async fn a_task_wakes_one_node_that_can_take_it() {
    let mut store = store();
    let nodes = ["one", "two", "three"].map(|key| join(&mut store, key));
    let cluster = store.get_mut("c").unwrap();
    let seats = nodes.each_ref().map(|agent| cluster.sit(agent));

    command(&mut store, "job", &["node:two"]);
    command(&mut store, "job", &["node:nobody"]);

    let mut told = Vec::new();

    for (_, wake) in &seats {
        told.push(woken(wake).await);
    }

    assert_eq!(told, [false, true, false]);
}

#[tokio::test]
async fn a_woken_node_that_goes_away_passes_the_task_on() {
    let mut store = store();
    let nodes = [NODE, "other"].map(|key| join(&mut store, key));
    let cluster = store.get_mut("c").unwrap();
    let (first, second) = (cluster.sit(&nodes[0]), cluster.sit(&nodes[1]));

    let id = command(&mut store, "job", &[]);

    assert!(woken(&first.1).await);
    assert!(!woken(&second.1).await);

    let cluster = store.get_mut("c").unwrap();

    cluster.stand(first.0);

    assert!(woken(&second.1).await);
    assert_eq!(cluster.take(&nodes[1], Some(second.0)).unwrap().task_id, id);
}

#[tokio::test]
async fn each_task_taken_offers_the_next_one() {
    let mut store = store();
    let nodes = [NODE, "other"].map(|key| join(&mut store, key));

    for _ in 0..2 {
        command(&mut store, "job", &[]);
    }

    let cluster = store.get_mut("c").unwrap();
    let (_, wake) = cluster.sit(&nodes[1]);

    assert!(cluster.take(&nodes[0], None).is_some());
    assert!(woken(&wake).await);
}

#[tokio::test]
async fn a_delayed_task_wakes_a_node_when_its_delay_ends() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let id = command(&mut store, "job", &[]);

    task(&mut store, id).retry_at = Some(SystemTime::now() + Duration::from_secs(60));

    let (_, wake) = store.get_mut("c").unwrap().sit(&node);

    store.reap();

    assert!(!woken(&wake).await);

    skip_wait(&mut store, id);
    store.reap();

    assert!(woken(&wake).await);
}

#[tokio::test]
async fn an_agent_that_is_paused_or_leaves_stops_waiting() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let cluster = store.get_mut("c").unwrap();
    let (_, paused) = cluster.sit(&node);

    cluster.set_paused(Some(NODE), &node, true).unwrap();

    let (_, gone) = cluster.sit(&node);

    store.leave("c", Some(NODE), &node).unwrap();

    assert!(woken(&paused).await);
    assert!(woken(&gone).await);
}

#[test]
fn a_node_that_waits_is_online_and_one_that_lost_an_attempt_is_told() {
    let mut store = store();
    let node = join(&mut store, NODE);

    command(&mut store, "job", &[]);
    claim(&mut store, &node).unwrap();

    let cluster = store.get_mut("c").unwrap();
    let losses = cluster.losses(&node).unwrap();

    cluster.sit(&node);
    cluster.agents.get_mut(&node).unwrap().last_seen = Instant::now().checked_sub(Duration::from_secs(20)).unwrap();
    store.reap();

    assert!(store.get("c").unwrap().agents[&node].last_seen.elapsed() < Duration::from_secs(5));
    assert!(!losses.has_changed().unwrap());

    store.cancel_job("c", "job").unwrap();

    assert!(losses.has_changed().unwrap());
}

#[test]
fn a_repeated_key_finds_its_task_until_the_job_is_dropped() {
    let mut store = store();
    let spec = NewTask {
        job_id: "job".into(),
        command: Some("true".into()),
        request_key: Some("again".into()),
        ..NewTask::default()
    };

    let (id, repeated) = store.create_task("c", spec.clone(), 0).unwrap();

    assert!(!repeated);
    assert_eq!(store.create_task("c", spec.clone(), 0).unwrap(), (id, true));

    let other = NewTask {
        command: Some("false".into()),
        ..spec.clone()
    };

    assert_eq!(store.create_task("c", other, 0).unwrap_err().0, StatusCode::CONFLICT);

    store.cancel_job("c", "job").unwrap();

    assert!(store.get_mut("c").unwrap().drop_finished_job(Duration::ZERO));
    assert!(!store.create_task("c", spec, 0).unwrap().1);
}

#[test]
fn the_key_of_an_application_works_until_it_is_revoked() {
    let mut store = store();
    let request = NewApplication {
        name: "ci".into(),
        rules: Default::default(),
    };

    let digest = digest(&store.create_application("c", request).unwrap().key);

    assert_eq!(store.application_of(&digest), Some(("c".into(), "ci".into())));

    store.revoke_application("c", "ci").unwrap();

    assert_eq!(store.application_of(&digest), None);
}

#[test]
fn a_project_checked_a_moment_ago_is_checked_again_after_a_drop() {
    let mut store = store();
    let file = Bytes::from_static(b"file");
    let project = Project {
        files: vec![ProjectFile {
            path: "file".into(),
            sha: "f".repeat(64),
            size: 4,
            executable: false,
        }],
    };

    store.put_files("c", vec![("f".repeat(64), file)]).unwrap();
    store.put_project("c", "project", Bytes::from(serde_json::to_vec(&project).unwrap()), &project).unwrap();
    store.require_project("c", "project").unwrap();

    store.get_mut("c").unwrap().modules.get_mut(&"f".repeat(64)).unwrap().used = SystemTime::UNIX_EPOCH;

    assert!(store.get_mut("c").unwrap().drop_unused_module(Duration::from_secs(60)));
    assert!(store.require_project("c", "project").is_err());
}

#[test]
fn a_stage_that_waits_for_room_prepares_its_files_once() {
    let mut store = store();

    let request = RegisterRequest {
        name: "node".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        cpus: 1,
        memory_mb: 1024,
        shell: true,
        features: vec![FILES_FEATURE.into()],
        ..RegisterRequest::default()
    };
    let (agent, _) = store.register("c", NODE, request, Rules::default()).unwrap();

    let build = NewStage {
        name: "build".into(),
        command: "true".into(),
        shards: 1,
        memory_mb: 1,
        timeout_secs: 60,
        artifacts: vec!["a".into()],
        ..NewStage::default()
    };
    let next = NewStage {
        name: "next".into(),
        shards: 2,
        needs: vec!["build".into()],
        files_from: vec!["build".into()],
        artifacts: Vec::new(),
        ..build.clone()
    };
    let spec = NewWorkflow {
        stages: vec![build, next],
        ..NewWorkflow::default()
    };

    store.limits.cluster_tasks = 2;

    let (workflow, _) = store.submit_workflow("c", ReadyWorkflow::new(spec, None, 100).unwrap()).unwrap();
    let assignment = claim(&mut store, &agent).unwrap();

    let sender = Sender {
        agent_id: Some(agent.clone()),
        attempt_id: Some(assignment.attempt_id),
    };
    let left = ("a".into(), Bytes::from_static(b"left"), None);

    store.put_output("c", NODE, assignment.task_id, &sender, left).unwrap();

    let completion = Completion {
        agent_id: agent,
        attempt_id: assignment.attempt_id,
        completed: true,
        outcome: "ended".into(),
        fuel_used: 0,
        elapsed_ms: 1,
    };

    store.complete("c", Some(NODE), assignment.task_id, &completion).unwrap();

    let prepared = |store: &Store| store.get("c").unwrap().workflows[&workflow].prepared("next");
    let first = prepared(&store).unwrap();

    store.reap();

    assert!(Arc::ptr_eq(&first, &prepared(&store).unwrap()));
    assert_eq!(store.get("c").unwrap().bytes, walked_bytes(store.get("c").unwrap()));

    store.limits.cluster_tasks = 3;
    store.reap();

    assert!(prepared(&store).is_none());
    assert_eq!(store.get("c").unwrap().tasks.len(), 3);
}

#[test]
fn jobs_take_turns_and_the_tasks_of_each_stay_in_order() {
    let mut store = store();
    let agent = join(&mut store, NODE);

    for job in ["large", "large", "large", "large"] {
        command(&mut store, job, &[]);
    }

    let next = |store: &mut Store| {
        let id = claim(store, &agent).unwrap().task_id;

        task(store, id).set(Status::Done);
        store.get_mut("c").unwrap().record_task(id);

        id
    };

    assert_eq!(next(&mut store), 1);

    command(&mut store, "small", &[&format!("node:{NODE}")]);
    command(&mut store, "other", &[]);

    assert_eq!([(); 5].map(|()| next(&mut store)), [2, 5, 6, 3, 4]);
}

#[test]
fn a_job_is_created_whole_or_not_at_all() {
    let mut store = store();
    let agent = join(&mut store, NODE);

    let spec = |command: &str| NewTask {
        job_id: "job".into(),
        command: Some(command.into()),
        ..NewTask::default()
    };
    let job = |tasks: &[NewTask]| {
        ReadyJob::new(NewJob {
            request_key: Some("key".into()),
            tasks: tasks.to_vec(),
        })
    };
    let bad = NewTask {
        retries: Some(100),
        ..spec("true")
    };
    let staged = NewTask {
        input_names: vec!["in".into()],
        ..spec("cat in")
    };
    let elsewhere = NewTask {
        job_id: "other".into(),
        ..spec("true")
    };

    assert!(job(&[]).is_err());
    assert!(job(&[spec("one"), elsewhere]).is_err());
    assert_eq!(
        store.submit_job("c", None, job(&[spec("one"), bad]).unwrap()).unwrap_err().1,
        "task 2: a task can have at most 10 retries"
    );
    assert!(store.get("c").unwrap().tasks.is_empty());

    let sent = [spec("one"), staged, spec("three")];

    assert_eq!(store.submit_job("c", None, job(&sent).unwrap()).unwrap(), (vec![1, 2, 3], false));
    assert_eq!(store.submit_job("c", None, job(&sent).unwrap()).unwrap(), (vec![1, 2, 3], true));

    for other in [&sent[..2], &[sent.as_slice(), &sent[..1]].concat(), &[spec("other"), sent[1].clone(), sent[2].clone()]] {
        assert_eq!(store.submit_job("c", None, job(other).unwrap()).unwrap_err().0, StatusCode::CONFLICT);
    }

    assert_eq!(claim(&mut store, &agent).unwrap().task_id, 1);
    assert!(matches!(task(&mut store, 2).status, Status::Staging));
    assert!(matches!(task(&mut store, 3).status, Status::Pending));

    store.limits.cluster_tasks = 4;

    let more = ReadyJob::new(NewJob {
        request_key: None,
        tasks: vec![spec("four"), spec("five")],
    });

    assert_eq!(store.submit_job("c", None, more.unwrap()).unwrap_err().0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(store.get("c").unwrap().tasks.len(), 3);
}

#[test]
fn clusters_that_change_at_once_stay_within_the_limits_of_the_server() {
    const CLUSTERS: usize = 8;
    const TASKS: usize = 50;
    const NODES: usize = 5;

    let limits = Limits {
        total_tasks: TASKS,
        total_nodes: NODES,
        ..Limits::default()
    };
    let first = Store::new(limits, Journal::default());

    let fill = |mut store: Store, id: String| {
        let spec = NewTask {
            job_id: "job".into(),
            command: Some("true".into()),
            ..NewTask::default()
        };
        let tasks = (0..TASKS).filter(|_| store.create_task(&id, spec.clone(), 0).is_ok()).count();

        let nodes = (0..NODES)
            .filter(|node| store.register(&id, &format!("key {node}"), RegisterRequest::default(), Rules::default()).is_ok())
            .count();

        (store, tasks, nodes)
    };

    let filled: Vec<(Store, usize, usize)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..CLUSTERS)
            .map(|number| {
                let store = first.beside();

                scope.spawn(move || fill(store, format!("cluster {number}")))
            })
            .collect();

        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });

    assert_eq!(filled.iter().map(|(_, tasks, _)| tasks).sum::<usize>(), TASKS);
    assert_eq!(filled.iter().map(|(_, _, nodes)| nodes).sum::<usize>(), NODES);

    let held: Vec<&Cluster> = filled.iter().flat_map(|(store, ..)| store.clusters.values()).collect();
    let now = first.common.totals.now();

    assert_eq!(now.bytes, held.iter().map(|cluster| cluster.bytes).sum::<u64>());
    assert_eq!((now.tasks, now.nodes), (TASKS as u64, NODES as u64));

    drop(filled);

    assert_eq!(first.common.totals.now(), Default::default());
}

#[test]
fn a_refused_task_leaves_no_reservation() {
    let mut store = store();
    let before = store.common.totals.now();
    let spec = NewTask {
        job_id: "job".into(),
        command: Some("true".into()),
        ..NewTask::default()
    };

    store.limits.total_bytes = before.bytes;

    assert_eq!(store.create_task("c", spec.clone(), 0).unwrap_err().0, StatusCode::INSUFFICIENT_STORAGE);
    assert_eq!(store.common.totals.now(), before);

    store.limits.total_bytes = Limits::default().total_bytes;
    store.create_task("c", spec, 0).unwrap();

    let after = store.common.totals.now();

    assert_eq!((after.bytes, after.tasks), (store.get("c").unwrap().bytes, 1));
}

#[test]
fn stores_of_one_server_share_the_keys_and_the_numbers() {
    let mut store = store();
    let mut other = store.beside();
    let request = NewApplication {
        name: "one".into(),
        rules: Default::default(),
    };
    let key = store.create_application("c", request).unwrap().key;

    assert_eq!(other.application_of(&digest(&key)), Some(("c".into(), "one".into())));

    store.revoke_application("c", "one").unwrap();

    assert_eq!(other.application_of(&digest(&key)), None);

    let first = queue(&mut store, Some("true"));

    task(&mut store, first).set(Status::Done);
    store.get_mut("c").unwrap().record_task(first);
    store.limits.retention = Duration::ZERO;
    store.reap();

    assert!(store.get("c").is_none());
    assert_eq!(queue(&mut other, Some("true")), first + 1);
}

#[test]
fn a_full_cluster_takes_a_node_back() {
    let mut store = store();

    store.limits.cluster_nodes = 1;
    join(&mut store, NODE);
    join(&mut store, NODE);

    assert_eq!(
        store.register("c", "other", RegisterRequest::default(), Rules::default()).unwrap_err().0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[test]
fn a_trusted_node_is_checked_less_often_as_its_record_grows() {
    let checks = |valid| (0..5000).filter(|_| !spared(valid)).count();

    assert_eq!(checks(TRUSTED - 1), 5000);
    assert!((350..650).contains(&checks(TRUSTED)));
    assert!((20..90).contains(&checks(100)));
}

#[test]
fn a_dispute_without_a_third_node_ends_after_the_grace_window() {
    let mut store = store();
    let nodes = [join(&mut store, NODE), join(&mut store, "other")];
    let id = queue(&mut store, None);

    task(&mut store, id).spec.validate = true;

    for (agent, key) in nodes.iter().zip([NODE, "other"]) {
        claim(&mut store, agent).unwrap();
        task(&mut store, id).keep("out".into(), Bytes::new(), Some(key.into()));
        store.get_mut("c").unwrap().accept(id, key);
    }

    store.reap();

    assert!(matches!(task(&mut store, id).status, Status::Pending));

    task(&mut store, id).changed = SystemTime::now() - Duration::from_secs(61);
    join(&mut store, "third");
    store.reap();

    assert!(matches!(task(&mut store, id).status, Status::Pending));

    store.get_mut("c").unwrap().expel("third", Duration::ZERO);
    store.reap();

    assert!(task(&mut store, id).quarantined);
}

fn walked_bytes(cluster: &Cluster) -> u64 {
    let modules: u64 = cluster.modules.values().map(Weighed::weight).sum();
    let workflows: u64 = cluster.workflows.values().map(Weighed::weight).sum();

    modules + workflows + cluster.tasks.values().map(Weighed::weight).sum::<u64>()
}

/// The task a node takes when every task of the cluster is looked at.
fn walked_claim(cluster: &Cluster, agent_id: &str) -> Option<u64> {
    let mut loads: HashMap<String, Load> = HashMap::new();

    for task in cluster.tasks.values() {
        if let Status::Leased { agent, .. } = &task.status {
            loads.entry(agent.clone()).or_default().add(&task.spec);
        }
    }

    let agent = cluster.agents.get(agent_id)?;
    let load = loads.get(agent_id).copied().unwrap_or_default();

    if !agent.open(load) {
        return None;
    }

    let fits = |task: &Task| {
        task.claimable()
            && !task.voted(&agent.key)
            && agent.accepts(&task.spec)
            && agent.powered(&task.spec)
            && agent.holds(&task.spec, load)
            && !yields(&cluster.agents, &loads, agent_id, &task.spec, task.waited())
    };

    let ready = cluster.tasks.iter().filter(|(_, task)| fits(task));

    ready.map(|(id, task)| (cluster.jobs.turn(&task.spec.job_id), *id)).min().map(|(_, id)| id)
}

#[test]
fn the_totals_and_the_next_task_are_those_of_a_full_walk_after_any_change() {
    let mut store = store();
    let mut nodes: Vec<(String, String)> = Vec::new();
    let mut leases: Vec<(String, String, Assignment)> = Vec::new();
    let mut seed = 7u64;
    let mut claimed = 0;

    let mut draw = |most: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);

        (seed >> 33) as usize % most
    };

    store.limits.retry_delay = Duration::ZERO;

    for step in 0..4000 {
        let ids: Vec<u64> = store.get("c").unwrap().tasks.keys().copied().collect();
        let any = ids.get(draw(ids.len().max(1))).copied().unwrap_or_default();

        match draw(16) {
            0..=2 => {
                let spec = NewTask {
                    job_id: format!("job-{}", draw(40)),
                    module_sha: "sha".into(),
                    input_names: vec!["in".into()],
                    limits: LimitsSpec {
                        memory_mb: [100, 400, 900][draw(3)],
                        fuel: 1,
                        timeout_secs: 1,
                    },
                    command: (draw(2) == 0).then(|| "true".into()),
                    validate: false,
                    ..NewTask::default()
                };

                if let Ok((id, _)) = store.create_task("c", spec, draw(500) as u64) {
                    store.put_input("c", id, "in".into(), Bytes::from(vec![0; draw(300)])).unwrap();

                    if draw(4) > 0 {
                        store.get_mut("c").unwrap().send_task(id).unwrap();
                    }
                }
            }
            3..=4 => {
                let _ = store.put_input("c", any, "in".into(), Bytes::from(vec![0; draw(300)]));
                let _ = store.get_mut("c").unwrap().send_task(any);
            }
            5 if nodes.len() < 5 => {
                let key = format!("key-{step}");
                let id = join(&mut store, &key);

                nodes.push((id, key));
            }
            5..=8 if !nodes.is_empty() => {
                let (agent, key) = nodes[draw(nodes.len())].clone();
                let expected = walked_claim(store.get("c").unwrap(), &agent);
                let assignment = claim(&mut store, &agent);

                assert_eq!(assignment.as_ref().map(|assignment| assignment.task_id), expected);

                if let Some(assignment) = assignment {
                    claimed += 1;
                    leases.push((agent, key, assignment));
                }
            }
            9..=12 if !leases.is_empty() => {
                let index = draw(leases.len());
                let (agent, key, assignment) = &leases[index];
                let (id, attempt) = (assignment.task_id, assignment.attempt_id);
                let text = vec![b'x'; draw(200)];

                match draw(4) {
                    0 => {
                        let _ = store.append_log("c", Some(key), id, (agent, attempt), (0, &text));
                    }
                    1 => {
                        let name = if draw(2) == 0 { LOG_NAME } else { "out" };

                        let _ = store.put_output("c", key, id, &Sender::default(), (name.into(), text.into(), None));
                    }
                    _ => {
                        let completion = Completion {
                            agent_id: agent.clone(),
                            attempt_id: attempt,
                            completed: draw(3) > 0,
                            outcome: "ended".into(),
                            fuel_used: 0,
                            elapsed_ms: 1,
                        };

                        let _ = store.complete("c", Some(key), id, &completion);

                        leases.swap_remove(index);
                    }
                }
            }
            13 => {
                let _ = match draw(4) {
                    0 => store.cancel_job("c", &format!("job-{}", draw(40))),
                    _ => store.release_task("c", any),
                };
            }
            14 if draw(8) == 0 && !nodes.is_empty() => {
                let (agent, key) = nodes.swap_remove(draw(nodes.len()));

                match draw(2) {
                    0 => store.expel("c", &key),
                    _ => store.leave("c", Some(&key), &agent).unwrap(),
                }
            }
            15 if draw(4) == 0 => {
                let stage = NewStage {
                    name: "build".into(),
                    command: "true".into(),
                    shards: 2,
                    memory_mb: 1,
                    timeout_secs: 60,
                    ..NewStage::default()
                };

                let spec = NewWorkflow {
                    stages: vec![stage],
                    ..NewWorkflow::default()
                };

                let _ = store.submit_workflow("c", ReadyWorkflow::new(spec, None, 100).unwrap());
            }
            _ => store.reap(),
        }

        let cluster = store.get_mut("c").unwrap();

        cluster.recount();

        assert_eq!(cluster.bytes, walked_bytes(cluster));
    }

    assert!(claimed > 200, "only {claimed} tasks were claimed");
    assert!(!store.get("c").unwrap().workflows.is_empty());
}

#[test]
fn an_attempt_that_did_not_reach_its_node_costs_nothing() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let id = queue(&mut store, Some("true"));

    for attempt in 1..=2 * u64::from(MAX_LOSSES) {
        assert_eq!(claim(&mut store, &node).unwrap().attempt_id, attempt);

        store.get_mut("c").unwrap().give_back(&node, (id, attempt));

        assert!(task(&mut store, id).claimable());
    }

    let last = claim(&mut store, &node).unwrap().attempt_id;
    let cluster = store.get_mut("c").unwrap();

    cluster.give_back(&node, (id, last - 1));
    cluster.beat(id, Some(NODE), &node, last).unwrap();
    cluster.give_back(&node, (id, last));

    assert!(task(&mut store, id).leased(&node, last));
    assert_eq!(task(&mut store, id).losses, 0);

    task(&mut store, id).fail(Duration::ZERO);

    assert!(task(&mut store, id).failed());
}

#[test]
fn a_node_that_never_saw_an_attempt_gives_it_back() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let id = queue(&mut store, None);
    let attempt = claim(&mut store, &node).unwrap().attempt_id;

    store.get_mut("c").unwrap().compare(&node, &[]);

    assert!(task(&mut store, id).leased(&node, attempt));

    task(&mut store, id).leased = Instant::now().checked_sub(Duration::from_secs(21));
    store.get_mut("c").unwrap().compare("a-99", &[]);
    store.get_mut("c").unwrap().compare(&node, &[(id, attempt)]);

    assert!(task(&mut store, id).leased(&node, attempt));

    store.get_mut("c").unwrap().compare(&node, &[]);

    assert!(task(&mut store, id).claimable());
}

#[test]
fn a_cluster_that_was_emptied_goes_on_with_its_numbers() {
    let mut store = store();
    let first = queue(&mut store, Some("true"));

    task(&mut store, first).set(Status::Done);
    store.get_mut("c").unwrap().record_task(first);
    store.limits.retention = Duration::ZERO;
    store.reap();

    assert!(store.get("c").is_none());

    assert_eq!(queue(&mut store, Some("true")), first + 1);
}

#[test]
fn a_result_that_is_sent_again_is_taken_once() {
    let mut store = store();
    let node = join(&mut store, NODE);
    let id = queue(&mut store, Some("true"));
    let attempt = claim(&mut store, &node).unwrap().attempt_id;

    let result = |outcome: &str| Completion {
        agent_id: node.clone(),
        attempt_id: attempt,
        outcome: outcome.into(),
        completed: true,
        fuel_used: 0,
        elapsed_ms: 1,
    };

    store.complete("c", Some(NODE), id, &result("first")).unwrap();

    let events = task(&mut store, id).events.len();

    store.complete("c", Some(NODE), id, &result("first")).unwrap();

    assert_eq!(task(&mut store, id).events.len(), events);
    assert_eq!(store.complete("c", Some(NODE), id, &result("second")).unwrap_err().0, StatusCode::CONFLICT);
    assert_eq!(store.get("c").unwrap().agents[&node].completed, 1);
}
