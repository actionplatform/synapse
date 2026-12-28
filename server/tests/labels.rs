mod common;

use common::{admin, agent, start, status, BEAT};
use synapse_protocol::{NewTask, NodeLabels};
use synapse_server::Limits;

fn labelled(label: &str) -> NewTask {
    NewTask {
        job_id: "image".into(),
        command: Some("true".into()),
        runs_on: vec![label.into()],
        wait_for_node: true,
        ..NewTask::default()
    }
}

fn texts(list: &[&str]) -> Vec<String> {
    list.iter().map(|text| text.to_string()).collect()
}

fn labels(labels: Vec<String>) -> NodeLabels {
    NodeLabels {
        labels,
        ..NodeLabels::default()
    }
}

#[test]
fn a_node_changes_its_labels_and_keeps_its_id_and_its_task() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let first = owner.create_task(&labelled("docker")).unwrap().task_id;

    owner.ready(first).unwrap();
    worker.set_labels(&id, &labels(texts(&["docker", "linux"]))).unwrap();

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.task_id, first);

    worker.set_labels(&id, &labels(texts(&["linux"]))).unwrap();

    let nodes = owner.nodes().unwrap();

    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].agent_id, id);
    assert_eq!(nodes[0].labels, ["linux"]);
    assert_eq!(nodes[0].running, 1);
    assert_eq!(status(worker.heartbeat(first, &id, assignment.attempt_id, BEAT)), 200);
}

#[test]
fn only_the_node_itself_changes_its_labels() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (_, first) = agent(&base, &owner);
    let (second, id) = agent(&base, &owner);
    let docker = texts(&["docker"]);

    assert_ne!(status(second.set_labels(&first, &labels(docker.clone()))), 200);
    assert_ne!(status(owner.set_labels(&first, &labels(docker.clone()))), 200);
    assert_eq!(status(second.set_labels(&id, &labels(vec!["a".to_string(); 101]))), 400);
    assert!(owner.nodes().unwrap().iter().all(|node| node.labels.is_empty()));
}
