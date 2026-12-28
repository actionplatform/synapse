mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, finish, start, status, submit, BEAT};
use synapse_link::Link;
use synapse_protocol::{revoked, Attempt, Client};
use synapse_server::Limits;

const PREFACE: &[u8] = b"PRI * HTTP/2.0";

fn code<T>(result: anyhow::Result<T>) -> u16 {
    result.map_or_else(|error| status(Err::<T, _>(error)), |_| 200)
}

fn link(base: &str, node: &Client) -> Link {
    Link::new(base, node.token(), node.identity().unwrap()).unwrap()
}

fn until(ready: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(8);

    while Instant::now() < deadline {
        if ready() {
            return true;
        }

        thread::sleep(Duration::from_millis(50));
    }

    false
}

/// A proxy that keeps what the agent sends, and cuts HTTP/2 when it does not pass it.
struct Proxy {
    base: String,
    seen: Arc<Mutex<Vec<u8>>>,
}

impl Proxy {
    fn start(server: &str, http2: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = server.trim_start_matches("http://").to_string();
        let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
        let kept = seen.clone();

        thread::spawn(move || {
            for agent in listener.incoming().flatten() {
                let (server, kept) = (TcpStream::connect(&server).unwrap(), kept.clone());

                thread::spawn(move || pass(agent, server, http2, &kept));
            }
        });

        Self { base, seen }
    }

    fn saw(&self, text: &[u8]) -> bool {
        self.seen.lock().unwrap().windows(text.len()).any(|window| window == text)
    }
}

fn pass(mut agent: TcpStream, mut server: TcpStream, http2: bool, kept: &Mutex<Vec<u8>>) {
    let (mut answers, mut back) = (server.try_clone().unwrap(), agent.try_clone().unwrap());

    thread::spawn(move || {
        let _ = std::io::copy(&mut answers, &mut back);
        let _ = back.shutdown(Shutdown::Both);
    });

    let mut buffer = [0; 16 << 10];

    while let Ok(size) = agent.read(&mut buffer) {
        kept.lock().unwrap().extend_from_slice(&buffer[..size]);

        if size == 0 || (!http2 && buffer.starts_with(PREFACE)) || server.write_all(&buffer[..size]).is_err() {
            break;
        }
    }

    let _ = server.shutdown(Shutdown::Both);
    let _ = agent.shutdown(Shutdown::Both);
}

#[test]
fn a_task_a_log_and_files_travel_over_grpc() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (node, id) = agent(&base, &owner);
    let link = link(&base, &node);
    let content = vec![7; 700 << 10];
    let (task, sha) = submit(&owner, "job", &content);
    let assignment = link.next(&id).unwrap().unwrap();

    let attempt = Attempt {
        agent_id: id.clone(),
        id: assignment.attempt_id,
    };

    assert_eq!(assignment.task_id, task);
    assert!(link.get_module(&sha).unwrap() == content);
    assert!(link.get_input(task, "in.txt").unwrap() == content);

    link.heartbeat(task, &id, attempt.id, BEAT).unwrap();
    link.append_log(task, &id, attempt.id, 0, b"first ".to_vec()).unwrap();
    link.append_log(task, &id, attempt.id, 6, b"second".to_vec()).unwrap();

    assert_eq!(owner.get_log(task).unwrap(), b"first second");

    link.put_output(task, &attempt, "out.bin", content.clone()).unwrap();
    link.put_output(task, &attempt, "empty", Vec::new()).unwrap();
    finish(&node, &id, &assignment).unwrap();

    assert!(owner.get_output(task, "out.bin").unwrap() == content);
    assert!(owner.get_output(task, "empty").unwrap().is_empty());
    assert_eq!(status(link.put_output(task, &attempt, "late", Vec::new())), 409);
    assert_eq!(status(link.append_log(task, &id, attempt.id, 12, b"x".to_vec())), 409);
    assert_eq!(status(link.heartbeat(task, &id, attempt.id, BEAT)), 409);
}

#[test]
fn the_rules_are_those_of_the_http_api() {
    let limits = Limits {
        upload_bytes: 1 << 20,
        ..Limits::default()
    };
    let base = start(limits);
    let (owner, stranger) = (admin(&base), admin(&base));
    let (node, id) = agent(&base, &owner);
    let (other, other_id) = agent(&base, &owner);
    let (intruder, intruder_id) = agent(&base, &stranger);
    let (task, sha) = submit(&owner, "job", b"secret");
    let assignment = link(&base, &node).next(&id).unwrap().unwrap();

    let attempt = Attempt {
        agent_id: id.clone(),
        id: assignment.attempt_id,
    };

    let line = || b"x".to_vec();

    for (node, own) in [(&other, &other_id), (&intruder, &intruder_id)] {
        let link = link(&base, node);

        assert_eq!(status(link.next(&id)), status(node.next(&id)));
        assert_eq!(status(link.get_input(task, "in.txt")), status(node.get_input(task, "in.txt")));
        assert_eq!(code(link.get_module(&sha)), code(node.get_module(&sha)));
        assert_eq!(status(link.append_log(task, &id, 1, 0, line())), status(node.append_log(task, &id, 1, 0, line())));
        assert_eq!(status(link.heartbeat(task, own, attempt.id, BEAT)), status(node.heartbeat(task, own, attempt.id, BEAT)));
        assert_eq!(
            status(link.put_output(task, &attempt, "x", line())),
            status(node.put_output(task, Some(&attempt), "x", line()))
        );
    }

    let unknown = common::node(&base, owner.token());

    assert_eq!(status(link(&base, &unknown).next(&id)), 401);
    assert_eq!(status(link(&base, &node).put_output(task, &attempt, "big", vec![0; (1 << 20) + 1])), 413);
}

#[test]
fn an_attempt_taken_back_is_told_at_once() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (node, id) = agent(&base, &owner);
    let link = link(&base, &node);
    let (task, _) = submit(&owner, "job", b"payload");
    let assignment = link.next(&id).unwrap().unwrap();
    let lost: Arc<AtomicBool> = Arc::default();
    let _watch = link.watch(task, assignment.attempt_id, lost.clone());

    link.heartbeat(task, &id, assignment.attempt_id, BEAT).unwrap();
    thread::sleep(Duration::from_millis(1500));

    assert!(!lost.load(Ordering::Relaxed));

    owner.cancel_job("job").unwrap();

    assert!(until(|| lost.load(Ordering::Relaxed)));
}

#[test]
fn a_revoked_node_stops_waiting() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (node, id) = agent(&base, &owner);
    let link = link(&base, &node);

    let waiting = thread::spawn(move || {
        let started = Instant::now();

        (link.next(&id), started.elapsed())
    });

    thread::sleep(Duration::from_secs(1));
    owner.revoke(&node.identity().unwrap().public_key()).unwrap();

    let (answer, waited) = waiting.join().unwrap();

    assert!(revoked(&answer.unwrap_err()));
    assert!(waited < Duration::from_secs(8), "{waited:?}");
}

#[test]
fn a_call_over_http_1_is_refused() {
    let base = start(Limits::default());
    let answer = reqwest::blocking::Client::new().post(format!("{base}/synapse.v1.Agent/Work")).send().unwrap();

    assert_eq!(answer.status().as_u16(), 505);
}

#[test]
fn an_unknown_path_is_not_a_grpc_call() {
    let base = start(Limits::default());
    let answer = reqwest::blocking::get(format!("{base}/nothing")).unwrap();

    assert_eq!(answer.status().as_u16(), 404);
}

fn large_outputs_through(http2: bool) -> Proxy {
    let limits = Limits {
        upload_bytes: 1 << 20,
        ..Limits::default()
    };
    let base = start(limits);
    let owner = admin(&base);
    let proxy = Proxy::start(&base, http2);
    let _machine = Machine::start(&proxy.base, &owner);
    let line = |size: u32| format!("echo first; head -c {size} /dev/zero | tr '\\0' x | tee big; echo; echo last");

    let long = send(&owner, &shell("long", &line(3 << 20)));

    assert_eq!(wait(&owner, "long", ended).done, 1);

    let log = String::from_utf8(owner.get_log(long).unwrap()).unwrap();

    assert!(log.len() <= 1 << 20, "{}", log.len());
    assert!(log.starts_with("first") && log.contains("bytes left out") && log.trim_end().ends_with("last"));

    let mut task = shell("large", &line(2 << 20));

    task.artifacts = vec!["big".into()];
    send(&owner, &task);

    let info = wait(&owner, "large", ended);
    let outcome = info.tasks[0].outcome.clone().unwrap_or_default();

    assert_eq!(info.failed, 1);
    assert!(outcome.contains("big: its 2097152 bytes are more than the 1048576"), "{outcome}");

    proxy
}

#[test]
fn an_output_above_the_limit_of_the_server_is_not_sent() {
    large_outputs_through(true);

    assert!(!large_outputs_through(false).saw(b"/outputs/big"));
}

fn command_through(http2: bool) -> Proxy {
    let base = start(Limits::default());
    let owner = admin(&base);
    let proxy = Proxy::start(&base, http2);
    let _machine = Machine::start(&proxy.base, &owner);
    let task = send(&owner, &shell("job", "echo hello"));

    assert_eq!(wait(&owner, "job", ended).done, 1);
    assert_eq!(owner.get_log(task).unwrap().trim_ascii(), b"hello");
    assert!(proxy.saw(PREFACE));

    proxy
}

#[test]
fn an_agent_asks_for_work_over_grpc() {
    let proxy = command_through(true);

    assert!(!proxy.saw(b"GET /v1/tasks/next"));
    assert!(!proxy.saw(b"/outputs/output.log"));
}

#[test]
fn an_agent_behind_a_proxy_without_http_2_works_over_http() {
    let proxy = command_through(false);

    assert!(proxy.saw(b"GET /v1/tasks/next"));
    assert!(proxy.saw(b"/outputs/output.log"));
}
