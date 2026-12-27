mod common;

use common::{admin, agent, start, status};
use synapse_protocol::{Sample, Usage};
use synapse_server::Limits;

fn usage() -> Usage {
    Usage {
        cpu_percent: Some(40.0),
        memory_used_mb: 1024,
        memory_total_mb: 4096,
        disk_free_mb: Some(10),
        disk_total_mb: Some(20),
        slots: 4,
        on_battery: None,
    }
}

#[test]
fn a_report_shows_in_the_list_of_nodes() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let silent = &owner.nodes().unwrap()[0];

    assert_eq!(silent.usage, None);
    assert!(silent.history.is_empty());

    worker.report_usage(&id, &usage()).unwrap();

    let node = &owner.nodes().unwrap()[0];
    let sample = Sample {
        cpu_percent: Some(40.0),
        memory_used_mb: 1024,
    };

    assert_eq!(node.usage, Some(usage()));
    assert_eq!(node.history, vec![sample]);
}

#[test]
fn only_the_node_itself_reports_its_usage() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (_, first) = agent(&base, &owner);
    let (second, _) = agent(&base, &owner);

    assert_eq!(status(second.report_usage(&first, &usage())), 403);
    assert_eq!(status(owner.report_usage(&first, &usage())), 403);
    assert!(owner.nodes().unwrap().iter().all(|node| node.usage.is_none()));
}

#[test]
fn a_node_that_cannot_tell_its_cpu_use_reports_the_rest() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let partial = Usage {
        cpu_percent: None,
        on_battery: Some(true),
        ..usage()
    };

    worker.report_usage(&id, &partial).unwrap();

    let node = &owner.nodes().unwrap()[0];

    assert_eq!(node.usage, Some(partial));
    assert_eq!(node.history[0].cpu_percent, None);
    assert_eq!(node.on_battery, Some(true));
}
