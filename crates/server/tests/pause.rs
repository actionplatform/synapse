mod common;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::{admin, agent, start, status, submit};
use synapse_agent::{Config, Control};
use synapse_protocol::{cluster, Client};
use synapse_server::Limits;

fn until(owner: &Client, state: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);

    while !owner.nodes().unwrap().iter().any(|node| node.state == state) {
        assert!(Instant::now() < deadline, "no node is {state}: {:?}", owner.nodes().unwrap());
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn an_agent_tells_when_it_is_paused_and_when_it_works_again() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let dir = std::env::temp_dir().join(format!("synapse-pause-{}", std::process::id()));
    let control = Arc::new(Control::default());

    control.set_paused(true);

    let config = Config {
        server: base,
        token: cluster::join_token(owner.token()),
        name: Some("phone".into()),
        concurrency: Some(1),
        memory_mb: Some(64),
        wasm_only: true,
        labels: Vec::new(),
        taints: Vec::new(),
        key_file: Some(dir.join("node.key")),
        work_dir: Some(dir.clone()),
        control: control.clone(),
    };

    let running = thread::spawn(move || synapse_agent::run(config));

    until(&owner, "paused");
    control.set_paused(false);
    until(&owner, "online");
    control.set_paused(true);
    until(&owner, "paused");

    assert_eq!(owner.nodes().unwrap().len(), 1);

    control.stop();
    running.join().unwrap().unwrap();
    until(&owner, "online");

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pause_ends_the_wait_for_a_task_and_keeps_new_ones_away() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let started = Instant::now();

    thread::scope(|scope| {
        let waiting = scope.spawn(|| worker.next(&id).unwrap());

        thread::sleep(Duration::from_millis(500));
        worker.report_pause(&id, true).unwrap();

        assert!(waiting.join().unwrap().is_none());
    });

    assert!(started.elapsed() < Duration::from_secs(10));

    let (task, _) = submit(&owner, "job", b"module");

    assert_eq!(owner.task(task).unwrap().nodes[0].lacks, ["an end of its pause: the node is paused"]);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, task);
    assert_eq!(owner.nodes().unwrap()[0].state, "busy");
}

#[test]
fn only_the_node_itself_reports_its_pause() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (_, first) = agent(&base, &owner);
    let (second, _) = agent(&base, &owner);

    assert_eq!(status(second.report_pause(&first, true)), 404);
    assert_eq!(status(owner.report_pause(&first, true)), 403);
    assert!(owner.nodes().unwrap().iter().all(|node| node.state == "online"));
}
