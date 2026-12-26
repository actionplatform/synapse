mod common;

use std::io::{Read, Write};
use std::net::TcpStream;

use common::{admin, machine, node, spec, start, status};
use reqwest::blocking::Client as Http;
use synapse_protocol::cluster;
use synapse_server::Limits;

fn begin_upload(base: &str, token: &str, address: &str, bytes: u64) -> TcpStream {
    let host = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host).unwrap();

    write!(
        stream,
        "PUT /v1/modules HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
         X-Forwarded-For: {address}\r\nContent-Length: {bytes}\r\n\r\nx"
    )
    .unwrap();

    stream
}

fn upload(base: &str, address: &str) -> u16 {
    Http::new()
        .put(format!("{base}/v1/modules"))
        .bearer_auth(cluster::create_token())
        .header("X-Forwarded-For", address)
        .body("module")
        .send()
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn unfinished_uploads_of_one_address_leave_room_for_the_others() {
    let base = start(Limits {
        upload_bytes: 1 << 20,
        inflight_bytes: 4 << 20,
        ..Limits::default()
    });

    let _held: Vec<TcpStream> =
        (0..8).map(|_| begin_upload(&base, &cluster::create_token(), "8.8.8.8", 1 << 20)).collect();

    std::thread::sleep(std::time::Duration::from_millis(500));

    assert_eq!(upload(&base, "8.8.8.8"), 503);
    assert_eq!(upload(&base, "1.1.1.1"), 200);
}

#[test]
fn a_request_without_a_body_needs_no_room() {
    let limits = Limits {
        upload_bytes: 1 << 20,
        inflight_bytes: 1 << 20,
        ..Limits::default()
    };
    let base = start(limits);
    let owner = admin(&base);
    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;
    let task = owner.create_task(&spec("job", &sha)).unwrap().task_id;

    owner.put_input(task, "in.txt", b"input".to_vec()).unwrap();

    let _held = begin_upload(&base, &cluster::create_token(), "8.8.8.8", 1 << 20);

    std::thread::sleep(std::time::Duration::from_millis(500));

    let host = base.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host).unwrap();
    let mut answer = String::new();

    write!(
        stream,
        "POST /v1/tasks/{task}/ready HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
        owner.token()
    )
    .unwrap();
    stream.read_to_string(&mut answer).unwrap();

    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[test]
fn a_node_with_oversized_details_is_refused() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let worker = node(&base, &cluster::join_token(owner.token()));

    let mut request = machine("node");
    request.labels = vec!["a".into(); 101];

    assert_eq!(status(worker.register(&request)), 400);

    request.labels = vec!["a".into(); 100];

    assert_eq!(status(worker.register(&request)), 200);

    request.name = "a".repeat(256);

    assert_eq!(status(worker.register(&request)), 400);
}
