mod common;

use common::{admin, machine, node, start, status};
use synapse_protocol::{cluster, RegisterRequest, PROTOCOL_VERSION};
use synapse_server::Limits;

#[test]
fn an_agent_of_this_or_the_previous_version_registers() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let worker = node(&base, &cluster::join_token(owner.token()));

    for protocol in [0, PROTOCOL_VERSION] {
        let request = RegisterRequest {
            protocol,
            ..machine("node")
        };

        assert_eq!(status(worker.register(&request)), 200);
    }
}

#[test]
fn a_registration_without_a_version_is_of_version_zero() {
    let body = r#"{"name":"old","os":"linux","arch":"x86_64","cpus":1,"memory_mb":1}"#;
    let request: RegisterRequest = serde_json::from_str(body).unwrap();

    assert_eq!(request.protocol, 0);
}

#[test]
fn an_agent_of_an_unknown_version_is_told_to_update_the_server() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let worker = node(&base, &cluster::join_token(owner.token()));

    let request = RegisterRequest {
        protocol: PROTOCOL_VERSION + 1,
        ..machine("node")
    };
    let refused = worker.register(&request).unwrap_err().to_string();

    assert!(refused.contains("426"), "{refused}");
    assert!(refused.contains("update the server"), "{refused}");
    assert!(owner.nodes().unwrap().is_empty());
}

#[test]
fn the_browser_worker_speaks_the_version_of_the_protocol() {
    let script = include_str!("../src/worker/agent.js");

    assert!(script.contains(&format!("const PROTOCOL_VERSION = {PROTOCOL_VERSION};")));
}
