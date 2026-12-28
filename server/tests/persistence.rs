mod common;

use std::time::{Duration, Instant};

use common::{
    admin, agent, credentials, database, enroll, finish, machine, node, query, report, spec, sqlite, status, submit, Server,
    BEAT, PASSWORD,
};
use synapse_protocol::{cluster, Client, Hours, NewTask, NodeLimits};
use synapse_server::{Limits, Options, Storage};

fn at(base: &str, client: &Client) -> Client {
    let moved = Client::new(base, client.token()).unwrap();

    match client.identity() {
        Some(identity) => moved.with_identity(identity),
        None => moved,
    }
}

fn start(database: &Storage) -> Server {
    Server::start(database.clone(), Limits::default())
}

fn command(job: &str) -> NewTask {
    NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        ..spec(job, "")
    }
}

#[test]
fn results_and_queued_work_survive_a_crash() {
    let database = database();
    let server = start(&database);
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);

    let (finished, _) = submit(&owner, "finished", b"one");
    let assignment = worker.next(&id).unwrap().unwrap();
    worker.put_output(finished, None, "out.txt", b"result".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    let (queued, sha) = submit(&owner, "queued", b"two");
    let staged = owner.create_task(&spec("staged", &sha)).unwrap().task_id;
    let used = owner.cluster().unwrap().storage_bytes;

    server.kill();

    let server = start(&database);
    let owner = at(&server.base, &owner);
    let worker = at(&server.base, &worker);

    let job = owner.job("finished").unwrap();
    assert_eq!(job.done, 1);
    assert_eq!(job.tasks[0].agent.as_deref(), Some("node"));
    assert_eq!(job.tasks[0].elapsed_ms, Some(1));
    assert_eq!(owner.get_output(finished, "out.txt").unwrap(), b"result");
    assert_eq!(status(owner.get_input(finished, "in.txt")), 404);
    assert_eq!(owner.job("queued").unwrap().pending, 1);
    assert!(owner.cluster().unwrap().storage_bytes.abs_diff(used) < 1024);

    owner.put_input(staged, "in.txt", b"three".to_vec()).unwrap();
    owner.ready(staged).unwrap();

    assert_eq!(status(worker.next(&id)), 404);

    let id = enroll(&worker, "node");
    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.task_id, queued);
    assert_eq!(worker.get_module(&sha).unwrap(), b"two");
    assert_eq!(worker.get_input(queued, "in.txt").unwrap(), b"two");

    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(owner.create_task(&command("next")).unwrap().task_id, staged + 1);
    server.stop();
}

#[test]
fn running_tasks_go_back_to_the_queue_when_their_node_joins_again_after_a_restart() {
    let database = database();
    let mut server = start(&database);
    let owner = admin(&server.base);
    let (worker, _) = agent(&server.base, &owner);
    let (task, _) = submit(&owner, "job", b"payload");

    for attempt in 1..=3 {
        let owner = at(&server.base, &owner);
        let worker = at(&server.base, &worker);
        let id = enroll(&worker, "node");
        let assignment = worker.next(&id).unwrap().unwrap();

        assert_eq!((assignment.task_id, assignment.attempt_id), (task, attempt));
        assert_eq!(worker.get_input(task, "in.txt").unwrap(), b"payload");

        worker.put_output(task, None, "partial.txt", b"half".to_vec()).unwrap();
        server.stop();
        server = start(&database);

        let owner = at(&server.base, &owner);
        let worker = at(&server.base, &worker);

        assert_eq!(owner.job("job").unwrap().running, 1);

        let id = enroll(&worker, "node");
        let job = owner.job("job").unwrap();

        assert_eq!(job.running, 0);
        assert_eq!(job.pending, usize::from(attempt < 3));
        assert_eq!(job.failed, usize::from(attempt == 3));

        if attempt < 3 {
            assert!(job.tasks[0].outputs.is_empty());
        }

        assert_eq!(status(finish(&worker, &id, &assignment)), 409);
    }

    server.stop();
}

#[test]
fn an_interrupted_command_goes_back_to_the_queue() {
    let database = database();
    let server = start(&database);
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let task = owner.create_task(&command("job")).unwrap().task_id;

    owner.ready(task).unwrap();
    worker.next(&id).unwrap().unwrap();
    server.kill();

    let server = start(&database);

    enroll(&at(&server.base, &worker), "node");

    let job = at(&server.base, &owner).job("job").unwrap();

    assert_eq!((job.failed, job.pending), (0, 1));
    server.stop();
}

#[test]
fn an_attempt_goes_on_after_a_restart_and_ends_once() {
    let database = database();
    let server = start(&database);
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let (task, _) = submit(&owner, "job", b"payload");
    let assignment = worker.next(&id).unwrap().unwrap();

    worker.put_output(task, None, "early.txt", b"early".to_vec()).unwrap();
    server.kill();

    let server = start(&database);
    let owner = at(&server.base, &owner);
    let worker = at(&server.base, &worker);
    let (_, other) = agent(&server.base, &owner);

    assert_ne!(other, id);
    assert_eq!(owner.job("job").unwrap().running, 1);

    worker.heartbeat(task, &id, assignment.attempt_id, BEAT).unwrap();
    worker.put_output(task, None, "late.txt", b"late".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    let job = owner.job("job").unwrap();

    assert_eq!((job.done, job.tasks[0].attempts), (1, 1));
    assert_eq!(owner.get_output(task, "early.txt").unwrap(), b"early");
    assert_eq!(owner.get_output(task, "late.txt").unwrap(), b"late");
    assert_eq!(status(finish(&worker, &id, &assignment)), 200);
    assert_eq!(status(report(&worker, &id, &assignment, false)), 409);

    let job = owner.job("job").unwrap();

    assert_eq!((job.done, job.failed, job.tasks[0].attempts), (1, 0, 1));
    server.stop();
}

#[test]
fn clusters_stay_apart_and_revocations_hold_after_a_restart() {
    let database = database();
    let server = start(&database);
    let one = admin(&server.base);
    let two = admin(&server.base);
    let (worker, _) = agent(&server.base, &one);
    let identity = worker.identity().unwrap();
    let elsewhere = Client::new(&server.base, &cluster::join_token(two.token())).unwrap().with_identity(identity.clone());

    enroll(&elsewhere, "node");

    let (first, _) = submit(&one, "job", b"one");
    let (second, _) = submit(&two, "job", b"two");
    assert_eq!(first, second);

    one.revoke(&identity.public_key()).unwrap();
    two.drain(&identity.public_key()).unwrap();

    let limits = NodeLimits {
        cpu_millis: Some(1500),
        memory_mb: Some(512),
        hours: Some(Hours {
            from: 1320,
            to: 360,
        }),
    };

    two.limit(&identity.public_key(), &limits).unwrap();
    server.stop();

    let server = start(&database);
    let (one, two) = (at(&server.base, &one), at(&server.base, &two));

    assert_eq!(one.get_input(first, "in.txt").unwrap(), b"one");
    assert_eq!(two.get_input(second, "in.txt").unwrap(), b"two");
    assert_eq!(one.job("job").unwrap().total, 1);
    assert_eq!(admin(&server.base).job("job").unwrap().total, 0);

    let request = synapse_protocol::RegisterRequest {
        name: "node".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        cpus: 1,
        memory_mb: 1,
        shell: false,
        ..Default::default()
    };

    assert_eq!(status(at(&server.base, &worker).register(&request)), 401);
    assert_eq!(status(at(&server.base, &elsewhere).register(&request)), 200);
    assert!(two.nodes().unwrap()[0].drained);
    assert_eq!(two.nodes().unwrap()[0].limits, limits);
    server.stop();
}

#[test]
fn neither_the_admin_token_nor_the_password_is_stored() {
    let database = database();
    let server = start(&database);
    let owner = admin(&server.base);

    let session = owner.sign_in(&credentials(&owner.cluster().unwrap().email.unwrap())).unwrap().token;

    agent(&server.base, &owner);
    submit(&owner, "job", b"payload");
    server.stop();

    let dump = match &database {
        Storage::Sqlite(path) => vec![String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned()],
        _ => query(
            &database,
            "SELECT to_json(c)::text FROM clusters c UNION ALL SELECT to_json(n)::text FROM nodes n \
             UNION ALL SELECT to_json(t)::text FROM tasks t UNION ALL SELECT to_json(j)::text FROM jobs j \
             UNION ALL SELECT to_json(s)::text FROM sessions s UNION ALL SELECT to_json(e)::text FROM task_events e",
        ),
    };

    assert!(dump.iter().any(|row| row.contains("in.txt")));

    for row in dump {
        assert!(!row.contains("syn_admin_") && !row.contains(PASSWORD), "{row}");
        assert!(!row.contains(&session[12..]), "{row}");
        assert!(!row.contains(&owner.token()[10..]), "{row}");
    }
}

#[test]
fn expired_state_leaves_the_database() {
    let database = database();
    let server = Server::start(
        database.clone(),
        Limits {
            retention: Duration::from_secs(1),
            ..Limits::default()
        },
    );
    let owner = admin(&server.base);

    submit(&owner, "job", b"payload");
    std::thread::sleep(Duration::from_secs(5));
    server.stop();

    for (table, count) in [("clusters", "1"), ("modules", "0"), ("jobs", "0"), ("tasks", "0"), ("blobs", "0")] {
        assert_eq!(query(&database, &format!("SELECT count(*) FROM {table}")), [count], "{table}");
    }
}

#[test]
fn a_lost_connection_is_recovered_without_losing_changes() {
    let database = database();

    if !matches!(database, Storage::Postgres(_)) {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");
        return;
    }

    let server = start(&database);
    let owner = admin(&server.base);

    owner.create_task(&command("before")).unwrap();
    let ended = query(
        &database,
        "SELECT pg_terminate_backend(pid) FROM pg_locks \
         WHERE locktype = 'advisory' AND objid::bigint = hashtext('synapse ' || current_schema())::bigint & 4294967295",
    );
    assert_eq!(ended, ["t"]);

    owner.create_task(&command("after")).unwrap();
    server.kill();

    let server = start(&database);
    let owner = at(&server.base, &owner);

    assert_eq!(owner.job("before").unwrap().total, 1);
    assert_eq!(owner.job("after").unwrap().total, 1);
    server.stop();
}

#[test]
fn a_second_server_waits_for_the_first_one() {
    let database = database();
    let first = start(&database);
    let owner = admin(&first.base);

    owner.nodes().unwrap();

    let second = start(&database);

    owner.create_task(&command("job")).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    owner.create_task(&command("job")).unwrap();
    first.stop();

    let started = Instant::now();

    assert_eq!(at(&second.base, &owner).job("job").unwrap().total, 2);
    assert!(started.elapsed() < Duration::from_secs(10));
    second.stop();
}

#[test]
fn text_with_a_null_character_does_not_stop_the_server() {
    let database = database();
    let server = start(&database);
    let owner = admin(&server.base);

    assert_eq!(status(owner.create_task(&command("a\0b"))), 400);

    let odd = NewTask {
        args: vec!["a\0b".into()],
        ..command("job")
    };
    let task = owner.create_task(&odd).unwrap().task_id;
    owner.ready(task).unwrap();

    let worker = node(&server.base, &cluster::join_token(owner.token()));
    let id = enroll(&worker, "no\0de");
    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.args, ["a\0b"]);

    finish(&worker, &id, &assignment).unwrap();
    server.kill();

    let server = start(&database);
    let job = at(&server.base, &owner).job("job").unwrap();

    assert_eq!(job.done, 1);
    assert_eq!(job.tasks[0].agent.as_deref(), Some("node"));
    server.stop();
}

#[test]
fn an_unreachable_database_address_is_an_error() {
    let server = Server::start(Storage::Postgres("not an address".into()), Limits::default());

    assert!(server.wait().is_err());
}

#[test]
fn a_sqlite_file_is_private_and_belongs_to_one_server() {
    let database = sqlite();
    let Storage::Sqlite(path) = &database else { unreachable!() };
    let first = start(&database);

    admin(&first.base).nodes().unwrap();

    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions()) & 0o777, 0o600);

    let refused = start(&database).wait().unwrap_err().to_string();

    assert!(refused.contains("another server is using it") && refused.contains(path.to_str().unwrap()), "{refused}");
    first.stop();
}

#[test]
fn a_new_sqlite_file_keeps_the_revoked_nodes_of_the_registry() {
    let database = sqlite();
    let Storage::Sqlite(path) = &database else { unreachable!() };
    let registry = path.with_extension("json");
    let options = |storage: &Storage| Options {
        registry: Some(registry.clone()),
        storage: storage.clone(),
        ..Options::default()
    };

    let server = Server::with(options(&Storage::Memory));
    let owner = admin(&server.base);
    let (worker, _) = agent(&server.base, &owner);

    owner.revoke(&worker.identity().unwrap().public_key()).unwrap();
    server.stop();

    for _ in 0..2 {
        let server = Server::with(options(&database));

        assert_eq!(status(at(&server.base, &worker).register(&machine("node"))), 401);
        agent(&server.base, &at(&server.base, &owner));
        server.stop();

        let _ = std::fs::remove_file(&registry);
    }
}

/// A state written before clusters had owners, with the cluster of `client`.
fn old_state(client: &Client) -> Storage {
    let database = database();
    let id = cluster::id(&cluster::join_token(client.token()));

    match &database {
        Storage::Sqlite(path) => {
            let connection = rusqlite::Connection::open(path).unwrap();

            connection.execute_batch(include_str!("../src/database/sqlite.sql")).unwrap();
            connection.execute("INSERT INTO clusters (id, next_task) VALUES (?1, 7)", [id]).unwrap();
        }
        _ => {
            query(
                &database,
                &format!(
                    "CREATE TABLE clusters (id TEXT PRIMARY KEY, next_task BIGINT NOT NULL DEFAULT 0, \
                     created_at TIMESTAMPTZ NOT NULL DEFAULT now()); \
                     INSERT INTO clusters (id, next_task) VALUES ('{id}', 7)"
                ),
            );
        }
    }

    database
}

#[test]
fn a_cluster_from_before_the_owners_keeps_working_and_can_get_one() {
    let old = Client::new("", &cluster::create_token()).unwrap();
    let database = old_state(&old);

    for _ in 0..2 {
        let server = start(&database);
        let owner = at(&server.base, &old);

        assert_eq!(owner.cluster().unwrap().email, None);
        agent(&server.base, &owner);
        assert!(owner.create_task(&command("job")).unwrap().task_id > 7);
        server.stop();
    }

    let server = start(&database);
    let owner = at(&server.base, &old);
    let account = credentials("old@example.com");

    owner.create_cluster(&account).unwrap();
    server.stop();

    let server = start(&database);
    let owner = at(&server.base, &old);

    assert_eq!(owner.cluster().unwrap().email.as_deref(), Some("old@example.com"));
    assert_eq!(status(admin(&server.base).create_cluster(&account)), 409);

    let session = owner.sign_in(&account).unwrap().token;

    server.stop();

    let server = start(&database);
    let signed_in = Client::new(&server.base, &session).unwrap();

    assert_eq!(signed_in.cluster().unwrap().join_token, cluster::join_token(old.token()));
    assert_eq!(signed_in.nodes().unwrap().len(), 0);
    server.stop();
}
