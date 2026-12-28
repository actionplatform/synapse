mod common;

use common::{admin, enroll, machine, node, start, status, submit};
use reqwest::blocking::Client as Http;
use synapse_protocol::identity::device;
use synapse_protocol::{cluster, replaced, Client, RegisterRequest};
use synapse_server::Limits;

fn on(device: &str) -> RegisterRequest {
    RegisterRequest {
        device: Some(device.into()),
        ..machine("phone")
    }
}

fn names(owner: &Client) -> Vec<String> {
    owner.nodes().unwrap().into_iter().map(|node| node.agent_id).collect()
}

#[test]
fn a_device_is_one_node_whatever_its_key() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let join = cluster::join_token(owner.token());
    let phone = device(&cluster::id(&join), "machine");
    let first = node(&base, &join);
    let old = first.register(&on(&phone)).unwrap().agent_id;
    let elsewhere = node(&base, &cluster::join_token(other.token()));

    elsewhere.register(&on(&phone)).unwrap();
    owner.drain(&first.identity().unwrap().public_key()).unwrap();

    let second = node(&base, &join);
    second.register(&on(&phone)).unwrap();

    assert_eq!(names(&owner).len(), 1);
    assert!(owner.nodes().unwrap()[0].drained);
    assert!(replaced(&first.next(&old).unwrap_err()));
    assert_eq!(other.nodes().unwrap().len(), 1);

    owner.revoke(&second.identity().unwrap().public_key()).unwrap();

    let third = node(&base, &join);
    let last = third.register(&on(&phone)).unwrap().agent_id;

    assert_eq!(names(&owner), [last]);
}

#[test]
fn a_node_without_the_join_token_does_not_take_the_place_of_another() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let join = cluster::join_token(owner.token());
    let phone = device(&cluster::id(&join), "machine");
    let victim = node(&base, &join);

    victim.register(&on(&phone)).unwrap();

    let known = node(&base, &join);

    enroll(&known, "known");

    let body = serde_json::to_vec(&on(&phone)).unwrap();
    let identity = known.identity().unwrap();
    let url = reqwest::Url::parse(&format!("{base}/v1/agents/register")).unwrap();
    let (time, nonce) = (synapse_protocol::identity::now(), synapse_protocol::identity::create_nonce());
    let id = cluster::id(&join);
    let host = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap());
    let message = synapse_protocol::identity::message(&synapse_protocol::identity::Request {
        host: &host,
        cluster: &id,
        method: "POST",
        target: "/v1/agents/register",
        time,
        nonce: &nonce,
        digest: &synapse_protocol::identity::digest(&body),
    });
    let answer = Http::new()
        .post(url)
        .header("content-type", "application/json")
        .header("x-synapse-cluster", &id)
        .header("x-synapse-key", identity.public_key())
        .header("x-synapse-time", time)
        .header("x-synapse-nonce", &nonce)
        .header("x-synapse-signature", identity.sign(&message))
        .body(body)
        .send()
        .unwrap();

    assert!(answer.status().is_success());
    assert_eq!(names(&owner).len(), 2);
}

#[test]
fn a_node_that_leaves_is_gone_and_gives_its_task_back() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let join = cluster::join_token(owner.token());
    let (worker, stranger) = (node(&base, &join), node(&base, &join));
    let id = enroll(&worker, "node");

    enroll(&stranger, "stranger");
    submit(&owner, "job", b"payload");
    worker.next(&id).unwrap().unwrap();

    assert_eq!(status(stranger.leave(&id)), 404);

    worker.leave(&id).unwrap();

    assert_eq!(names(&owner).len(), 1);
    assert_eq!(owner.job("job").unwrap().pending, 1);
    assert_eq!(status(worker.next(&id)), 404);
}
