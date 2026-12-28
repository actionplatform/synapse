mod common;

use common::{admin, agent, start, Server};
use reqwest::blocking::Client as Http;
use synapse_protocol::identity::{self, Request, OLD_SIGNATURE_UNTIL};
use synapse_protocol::{cluster, Client, RegisterResponse};
use synapse_server::{Limits, Options};

struct Captured {
    host: String,
    cluster: String,
    key: String,
    target: String,
    time: u64,
    nonce: Option<String>,
    signature: String,
}

impl Captured {
    fn new(base: &str, worker: &Client, id: &str) -> Self {
        let identity = worker.identity().unwrap();
        let host = base.trim_start_matches("http://").to_string();
        let cluster = cluster::id(worker.token());
        let target = format!("/v1/tasks/next?agent_id={id}&wait=0");
        let nonce = identity::create_nonce();
        let time = identity::now();

        let message = identity::message(&Request {
            host: &host,
            cluster: &cluster,
            method: "GET",
            target: &target,
            time,
            nonce: &nonce,
            digest: &identity::digest(b""),
        });

        Self {
            host,
            cluster,
            key: identity.public_key(),
            time,
            signature: identity.sign(&message),
            nonce: Some(nonce),
            target,
        }
    }

    fn old(worker: &Client, id: &str) -> Self {
        let new = Self::new("http://any", worker, id);
        let message = identity::old_message("GET", &new.target, new.time, &identity::digest(b""));

        Self {
            signature: worker.identity().unwrap().sign(&message),
            nonce: None,
            ..new
        }
    }

    fn send(&self, base: &str) -> u16 {
        let mut request = Http::new()
            .get(format!("{base}{}", self.target))
            .header("host", &self.host)
            .header("x-synapse-cluster", &self.cluster)
            .header("x-synapse-key", &self.key)
            .header("x-synapse-time", self.time)
            .header("x-synapse-signature", &self.signature);

        if let Some(nonce) = &self.nonce {
            request = request.header("x-synapse-nonce", nonce);
        }

        request.send().unwrap().status().as_u16()
    }
}

fn register_as(host: &str, base: &str, worker: &Client) -> String {
    let identity = worker.identity().unwrap();
    let body = serde_json::to_vec(&common::machine("node")).unwrap();
    let nonce = identity::create_nonce();
    let time = identity::now();

    let message = identity::message(&Request {
        host,
        cluster: &cluster::id(worker.token()),
        method: "POST",
        target: "/v1/agents/register",
        time,
        nonce: &nonce,
        digest: &identity::digest(&body),
    });

    Http::new()
        .post(format!("{base}/v1/agents/register"))
        .header("content-type", "application/json")
        .header("x-synapse-join", worker.token())
        .header("x-synapse-key", identity.public_key())
        .header("x-synapse-time", time)
        .header("x-synapse-nonce", nonce)
        .header("x-synapse-signature", identity.sign(&message))
        .body(body)
        .send()
        .unwrap()
        .json::<RegisterResponse>()
        .unwrap()
        .agent_id
}

#[test]
fn a_captured_request_cannot_be_sent_again() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let request = Captured::new(&base, &worker, &id);

    assert_eq!(request.send(&base), 204);
    assert_eq!(request.send(&base), 401);

    let stripped = Captured {
        nonce: None,
        ..request
    };

    assert_eq!(stripped.send(&base), 401);
}

#[test]
fn a_request_is_only_for_its_cluster_and_host() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let identity = worker.identity().unwrap();
    let elsewhere = Client::new(&base, &cluster::join_token(other.token())).unwrap().with_identity(identity);

    common::enroll(&elsewhere, "node");

    let moved = Captured {
        cluster: cluster::id(elsewhere.token()),
        ..Captured::new(&base, &worker, &id)
    };
    let redirected = Captured {
        host: "other.example".into(),
        ..Captured::new(&base, &worker, &id)
    };

    assert_eq!(moved.send(&base), 401);
    assert_eq!(redirected.send(&base), 401);
}

#[test]
fn a_server_that_knows_its_names_takes_no_other() {
    let server = Server::with(Options {
        hosts: vec!["synapse.example".into()],
        ..Options::default()
    });
    let owner = admin(&server.base);
    let worker = common::node(&server.base, &cluster::join_token(owner.token()));

    assert_eq!(common::status(worker.register(&common::machine("node"))), 401);

    let id = register_as("synapse.example", &server.base, &worker);

    let named = Captured {
        host: "proxy.internal".into(),
        ..Captured::new("http://synapse.example", &worker, &id)
    };

    assert_eq!(named.send(&server.base), 204);
    assert_eq!(Captured::new(&server.base, &worker, &id).send(&server.base), 401);
}

#[test]
fn the_old_signature_is_accepted_until_its_last_day() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let expected = if identity::now() < OLD_SIGNATURE_UNTIL { 204 } else { 401 };

    assert_eq!(Captured::old(&worker, &id).send(&base), expected);
}
