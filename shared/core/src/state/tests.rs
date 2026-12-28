use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use http::StatusCode;
use synapse_protocol::{Assignment, LimitsSpec, NewTask, NodeLimits, RegisterRequest};

use super::Store;
use crate::jobs::{backoff, Status, Task, MAX_LOSSES};
use crate::journal::Journal;
use crate::limits::Limits;
use crate::nodes::{spared, Rules, TRUSTED};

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

    task.inputs.insert("in".into(), Bytes::from_static(b"input"));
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
