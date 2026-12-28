mod common;

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use common::{admin, agent, credentials, email, node, start, status, Server, PASSWORD};
use reqwest::blocking::Client as Http;
use serde_json::json;
use sha2::{Digest, Sha256};
use synapse_protocol::{cluster, Client, Credentials};
use synapse_server::{local_key_file, Limits, Mail, Options};

const NEW_PASSWORD: &str = "a different long secret";

fn guest(base: &str) -> Client {
    Client::new(base, "").unwrap()
}

fn with_password(email: &str, password: &str) -> Credentials {
    Credentials {
        email: email.into(),
        password: password.into(),
    }
}

fn post(base: &str, path: &str, body: serde_json::Value, address: &str) -> (u16, String) {
    let answer = Http::new().post(format!("{base}{path}")).header("x-forwarded-for", address).json(&body).send().unwrap();

    (answer.status().as_u16(), answer.text().unwrap())
}

fn change(client: &Client, current: &str, password: &str) -> u16 {
    Http::new()
        .post(format!("{}/v1/password", client.base()))
        .bearer_auth(client.token())
        .json(&json!({ "current": current, "password": password }))
        .send()
        .unwrap()
        .status()
        .as_u16()
}

fn with_mail() -> (Server, mpsc::Receiver<(String, String)>) {
    let (send, inbox) = mpsc::channel();
    let mail = Mail::new("https://synapse.example.com/", move |to, text| {
        send.send((to.to_string(), text.to_string())).map_err(|error| error.to_string())
    });

    let server = Server::with(Options {
        mail: Some(mail.unwrap()),
        ..Options::default()
    });

    (server, inbox)
}

fn token_in(message: &str) -> String {
    let (_, rest) = message.split_once("https://synapse.example.com/reset#").unwrap();

    rest.split_whitespace().next().unwrap().to_string()
}

#[test]
fn an_email_owns_one_cluster() {
    let base = start(Limits::default());
    let one = Client::new(&base, &cluster::create_token()).unwrap();
    let two = Client::new(&base, &cluster::create_token()).unwrap();

    assert_eq!(status(one.nodes()), 401);
    assert_eq!(status(node(&base, &cluster::join_token(one.token())).register(&common::machine("node"))), 401);

    let info = one.create_cluster(&credentials(" Ana@Example.com ")).unwrap();

    assert_eq!(info.email.as_deref(), Some("ana@example.com"));
    assert_eq!(status(two.create_cluster(&credentials("ANA@example.com"))), 409);
    assert_eq!(status(two.nodes()), 401);
    assert_eq!(status(one.create_cluster(&credentials("ana@example.com"))), 200);
    assert_eq!(status(one.create_cluster(&with_password("ana@example.com", NEW_PASSWORD))), 409);
    assert_eq!(status(one.create_cluster(&credentials("bia@example.com"))), 409);
    assert_eq!(status(two.create_cluster(&credentials("not an email"))), 400);
    assert_eq!(status(two.create_cluster(&with_password("bia@example.com", "short"))), 400);
    assert_eq!(status(two.create_cluster(&credentials("bia@example.com"))), 200);
    assert!(one.nodes().unwrap().is_empty());
}

#[test]
fn an_owner_signs_in_with_the_password() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let email = owner.cluster().unwrap().email.unwrap();

    agent(&base, &owner);

    let session = guest(&base).sign_in(&credentials(&email.to_uppercase())).unwrap();
    let signed_in = Client::new(&base, &session.token).unwrap();

    assert_eq!(signed_in.nodes().unwrap().len(), 1);
    assert_eq!(signed_in.cluster().unwrap().join_token, cluster::join_token(owner.token()));

    let wrong = post(&base, "/v1/sessions", json!({ "email": email, "password": NEW_PASSWORD }), "8.8.8.8");
    let unknown = post(&base, "/v1/sessions", json!({ "email": common::email(), "password": PASSWORD }), "8.8.8.8");

    assert_eq!(wrong.0, 401);
    assert_eq!(wrong, unknown);

    signed_in.sign_out().unwrap();

    assert_eq!(status(signed_in.nodes()), 401);
    assert_eq!(status(owner.nodes()), 200);
}

#[test]
fn a_new_password_ends_the_sessions() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let email = owner.cluster().unwrap().email.unwrap();
    let session = guest(&base).sign_in(&credentials(&email)).unwrap().token;
    let signed_in = Client::new(&base, &session).unwrap();

    assert_eq!(change(&signed_in, NEW_PASSWORD, NEW_PASSWORD), 403);
    assert_eq!(change(&signed_in, PASSWORD, "short"), 400);
    assert_eq!(status(signed_in.nodes()), 200);
    assert_eq!(change(&signed_in, PASSWORD, NEW_PASSWORD), 200);
    assert_eq!(status(signed_in.nodes()), 401);
    assert_eq!(status(guest(&base).sign_in(&credentials(&email))), 401);
    assert_eq!(status(guest(&base).sign_in(&with_password(&email, NEW_PASSWORD))), 200);
    assert_eq!(status(owner.nodes()), 200);
}

#[test]
fn guesses_are_limited_per_email_and_per_address() {
    let base = start(Limits::default());
    let guess =
        |email: &str, address: &str| post(&base, "/v1/sessions", json!({ "email": email, "password": "wrong" }), address).0;

    let target = email();
    let answers: Vec<u16> = (0..21).map(|last| guess(&target, &format!("8.8.8.{last}"))).collect();

    assert!(answers[..20].iter().all(|answer| *answer == 401), "{answers:?}");
    assert_eq!(answers[20], 429);

    let answers: Vec<u16> = (0..51).map(|_| guess(&email(), "9.9.9.9")).collect();

    assert!(answers[..50].iter().all(|answer| *answer == 401), "{answers:?}");
    assert_eq!(answers[50], 429);
    assert_eq!(guess(&email(), "1.1.1.1"), 401);
}

#[test]
fn a_forgotten_password_is_replaced_through_the_email() {
    let (server, inbox) = with_mail();
    let base = &server.base;
    let owner = admin(base);
    let email = owner.cluster().unwrap().email.unwrap();
    let session = guest(base).sign_in(&credentials(&email)).unwrap().token;

    let known = post(base, "/v1/password/forgot", json!({ "email": email }), "8.8.8.8");
    let unknown = post(base, "/v1/password/forgot", json!({ "email": common::email() }), "8.8.8.8");

    assert_eq!(known, (202, String::new()));
    assert_eq!(known, unknown);

    let (to, message) = inbox.recv_timeout(Duration::from_secs(10)).unwrap();
    let token = token_in(&message);

    assert_eq!(to, email);
    assert!(inbox.recv_timeout(Duration::from_millis(500)).is_err());

    let reset = |token: &str, password: &str| {
        post(base, "/v1/password/reset", json!({ "token": token, "password": password }), "8.8.8.8").0
    };

    assert_eq!(reset("guess", NEW_PASSWORD), 400);
    assert_eq!(reset(&token, "short"), 400);
    assert_eq!(reset(&token, NEW_PASSWORD), 200);
    assert_eq!(reset(&token, PASSWORD), 400);

    assert_eq!(status(Client::new(base, &session).unwrap().nodes()), 401);
    assert_eq!(status(guest(base).sign_in(&credentials(&email))), 401);
    assert_eq!(status(guest(base).sign_in(&with_password(&email, NEW_PASSWORD))), 200);
}

#[test]
fn recoveries_are_limited_without_telling_who_exists() {
    let (server, inbox) = with_mail();
    let base = &server.base;
    let email = admin(base).cluster().unwrap().email.unwrap();
    let forgot = |email: &str, address: &str| post(base, "/v1/password/forgot", json!({ "email": email }), address).0;

    for last in 0..5 {
        assert_eq!(forgot(&email, &format!("8.8.8.{last}")), 202);
    }

    for _ in 0..3 {
        inbox.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    assert!(inbox.recv_timeout(Duration::from_millis(500)).is_err());

    let answers: Vec<u16> = (0..11).map(|_| forgot(&common::email(), "9.9.9.9")).collect();

    assert_eq!(answers[9..], [202, 429]);
}

#[test]
fn a_server_without_email_says_so_to_everyone() {
    let base = start(Limits::default());
    let email = admin(&base).cluster().unwrap().email.unwrap();
    let known = post(&base, "/v1/password/forgot", json!({ "email": email }), "8.8.8.8");

    assert_eq!(known.0, 501);
    assert_eq!(known, post(&base, "/v1/password/forgot", json!({ "email": common::email() }), "8.8.8.8"));
}

#[test]
fn the_machine_of_the_server_resets_a_password() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("keys-{}", std::process::id()));
    let server = Server::with(Options {
        local_keys: Some(folder.clone()),
        ..Options::default()
    });
    let base = &server.base;
    let email = admin(base).cluster().unwrap().email.unwrap();
    let file = local_key_file(&folder, base.rsplit(':').next().unwrap().parse().unwrap());
    let key = std::fs::read_to_string(&file).unwrap();

    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);

    assert_eq!(status(guest(base).reset_password("guess", &with_password(&email, NEW_PASSWORD))), 403);
    assert_eq!(status(guest(base).reset_password(&key, &with_password(&common::email(), NEW_PASSWORD))), 404);
    assert_eq!(status(guest(base).reset_password(&key, &with_password(&email, NEW_PASSWORD))), 200);
    assert_eq!(status(guest(base).sign_in(&with_password(&email, NEW_PASSWORD))), 200);

    let closed = start(Limits::default());

    assert_eq!(status(guest(&closed).reset_password("", &credentials(&email))), 403);
}

fn share(client: &Client, secret: &str) -> (u16, String) {
    let answer = Http::new()
        .post(format!("{}/v1/sessions/share", client.base()))
        .bearer_auth(client.token())
        .json(&json!({ "secret_sha256": hex::encode(Sha256::digest(secret)) }))
        .send()
        .unwrap();
    let code = answer.status().as_u16();
    let body: serde_json::Value = serde_json::from_str(&answer.text().unwrap()).unwrap_or_default();

    (code, body["code"].as_str().unwrap_or_default().to_string())
}

fn claim(base: &str, code: &str, secret: &str) -> (u16, String) {
    let (status, body) = post(base, "/v1/sessions/claim", json!({ "code": code, "secret": secret }), "8.8.8.8");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();

    (status, body["token"].as_str().unwrap_or_default().to_string())
}

#[test]
fn an_owner_gives_an_application_a_session_of_its_own() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);
    let email = owner.cluster().unwrap().email.unwrap();
    let signed_in = Client::new(&base, &guest(&base).sign_in(&credentials(&email)).unwrap().token).unwrap();

    agent(&base, &owner);

    for client in [&signed_in, &owner] {
        let (status, code) = share(client, "secret");
        let (claimed, token) = claim(&base, &code, "secret");
        let application = Client::new(&base, &token).unwrap();

        assert_eq!((status, claimed), (200, 200));
        assert_eq!(application.nodes().unwrap().len(), 1);
        assert_ne!(token, signed_in.token());
        assert_eq!(claim(&base, &code, "secret").0, 401);
        assert_eq!(share(&application, "secret").0, 403);
    }

    assert!(other.nodes().unwrap().is_empty());
}

#[test]
fn a_shared_session_needs_the_secret_and_the_owner() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let email = owner.cluster().unwrap().email.unwrap();
    let signed_in = Client::new(&base, &guest(&base).sign_in(&credentials(&email)).unwrap().token).unwrap();

    let code = share(&owner, "secret").1;

    assert_eq!(claim(&base, &code, "guess").0, 401);
    assert_eq!(claim(&base, &code, "secret").0, 401);
    assert_eq!(claim(&base, "", "").0, 401);

    let replaced = share(&owner, "secret").1;
    let last = share(&owner, "secret").1;

    assert_eq!(claim(&base, &replaced, "secret").0, 401);
    assert_eq!(share(&guest(&base), "secret").0, 401);
    assert_eq!(share(&node(&base, &cluster::join_token(owner.token())), "secret").0, 401);

    let application = Client::new(&base, &claim(&base, &last, "secret").1).unwrap();
    let waiting = share(&owner, "secret").1;

    assert_eq!(status(application.nodes()), 200);
    assert_eq!(change(&signed_in, PASSWORD, NEW_PASSWORD), 200);
    assert_eq!(status(application.nodes()), 401);
    assert_eq!(claim(&base, &waiting, "secret").0, 401);
}
