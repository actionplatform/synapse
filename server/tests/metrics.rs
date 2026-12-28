mod common;

use common::{admin, agent, database, query, status, submit, Server};
use reqwest::blocking::Client as Http;
use synapse_protocol::Client;
use synapse_server::{Limits, Options, Storage};

const TOKEN: &str = "the token of the operator";

fn read(base: &str, token: Option<&str>) -> (u16, String) {
    let request = Http::new().get(format!("{base}/metrics"));

    let answer = match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    };
    let answer = answer.send().unwrap();

    (answer.status().as_u16(), answer.text().unwrap())
}

fn value(text: &str, name: &str) -> f64 {
    let line = text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));

    line.unwrap_or_else(|| panic!("no {name} in {text}")).parse().unwrap()
}

#[test]
fn only_the_operator_reads_the_metrics() {
    let server = Server::with(Options {
        storage: database(),
        metrics_token: Some(TOKEN.into()),
        ..Options::default()
    });
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);

    submit(&owner, "secret-job", b"one");
    submit(&owner, "secret-job", b"two");
    worker.next(&id).unwrap().unwrap();

    for token in [None, Some(owner.token()), Some(worker.token()), Some("the token of the operato")] {
        assert_eq!(read(&server.base, token).0, 401);
    }

    let (status, text) = read(&server.base, Some(TOKEN));

    assert_eq!(status, 200);
    assert_eq!((value(&text, "synapse_tasks_pending"), value(&text, "synapse_tasks_running")), (1.0, 1.0));
    assert_eq!((value(&text, "synapse_nodes"), value(&text, "synapse_clusters")), (1.0, 1.0));

    for name in ["lock_wait_seconds", "lock_hold_seconds", "journal_batch_changes", "journal_commit_seconds"] {
        assert!(value(&text, &format!("synapse_{name}_count")) > 0.0, "{name}");
    }

    for name in ["secret-job", "node\"", &owner.cluster().unwrap().id] {
        assert!(!text.contains(name), "{name} in {text}");
    }

    server.stop();
}

#[test]
fn a_server_without_a_token_has_no_metrics() {
    let server = Server::start(Storage::Memory, Limits::default());

    assert_eq!(read(&server.base, None).0, 404);
    assert_eq!(read(&server.base, Some("")).0, 404);
}

#[test]
fn a_server_that_can_save_is_ready() {
    for storage in [Storage::Memory, database()] {
        let server = Server::start(storage, Limits::default());

        for _ in 0..3 {
            synapse_protocol::ready(&server.base).unwrap();
        }

        server.stop();
    }
}

#[test]
fn a_stopped_database_shows_in_the_readiness_and_in_the_journal() {
    let database = database();

    let Storage::Postgres(url) = &database else {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");

        return;
    };

    let door = common::door::Door::open(url);
    let server = Server::with(Options {
        storage: Storage::Postgres(door.address(url)),
        metrics_token: Some(TOKEN.into()),
        ..Options::default()
    });
    let owner = admin(&server.base);

    synapse_protocol::ready(&server.base).unwrap();
    door.close();
    std::thread::sleep(std::time::Duration::from_millis(1100));

    assert_eq!(status(synapse_protocol::ready(&server.base)), 503);

    let late = {
        let owner = Client::new(&server.base, owner.token()).unwrap();

        std::thread::spawn(move || owner.put_module(b"module".to_vec()).map(drop))
    };

    std::thread::sleep(std::time::Duration::from_secs(2));

    let (_, text) = read(&server.base, Some(TOKEN));

    assert!(value(&text, "synapse_journal_waiting_changes") >= 1.0);
    assert!(value(&text, "synapse_journal_waiting_bytes") >= 1.0);
    assert!(value(&text, "synapse_journal_oldest_seconds") >= 1.0);

    door.reopen();
    late.join().unwrap().unwrap();

    assert_eq!(status(synapse_protocol::ready(&server.base)), 200);
    assert_eq!(query(&database, "SELECT count(*) FROM modules"), ["1"]);

    server.stop();
}
