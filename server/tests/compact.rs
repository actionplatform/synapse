mod common;

use common::{admin, agent, spec, start};
use reqwest::blocking::Client as Http;
use synapse_server::Limits;

#[test]
fn a_compact_status_counts_without_the_tasks() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _agent = agent(&base, &owner);
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;

    owner.create_task(&spec("job", &sha)).unwrap();

    let counts = owner.job_counts("job").unwrap();
    let full = owner.job("job").unwrap();

    assert_eq!((counts.total, counts.staging, counts.tasks.len()), (1, 1, 0));
    assert_eq!((full.total, full.tasks.len()), (1, 1));
}

#[test]
fn a_list_of_nodes_can_leave_out_the_history() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _agent = agent(&base, &owner);
    let read = |query: &str| {
        Http::new().get(format!("{base}/v1/nodes{query}")).bearer_auth(owner.token()).send().unwrap().text().unwrap()
    };

    assert!(read("?history=false").contains("agent_id"));
    assert!(!read("?history=false").contains("\"history\""));
}
