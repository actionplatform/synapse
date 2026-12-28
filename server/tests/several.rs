mod common;

use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use common::door::Door;
use common::{admin, credentials, email, enroll, finish, machine, node, postgres, query, status, submit, Server};
use synapse_link::Link;
use synapse_protocol::application::{NewApplication, Rules};
use synapse_protocol::{cluster, Attempt, Client, Rejected};
use synapse_server::{Limits, Options, Storage};

const PARTS: usize = 16;
const PATIENCE: Duration = Duration::from_secs(90);
const WORK: Duration = Duration::from_millis(200);
const PAUSE: Duration = Duration::from_millis(100);

/// The parts of a test take many connections of the database, so the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;

    while !ready() {
        assert!(Instant::now() < deadline, "{what}");

        thread::sleep(PAUSE);
    }
}

fn limits() -> Limits {
    Limits {
        grace: Duration::from_secs(1),
        address_requests: 0,
        cluster_requests: 0,
        ..Limits::default()
    }
}

/// A server that shares the state with others.
fn join(storage: &Storage) -> Server {
    let address = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();

    Server::at(
        &address,
        Options {
            storage: storage.clone(),
            limits: limits(),
            peer_address: Some(format!("http://{address}")),
            ..Options::default()
        },
    )
}

/// The parts of each server that has any, from the fewest.
fn shares(storage: &Storage) -> Vec<usize> {
    let mut counts: Vec<usize> = query(storage, "SELECT count(*)::text FROM synapse_parts GROUP BY server")
        .iter()
        .map(|count| count.parse().unwrap())
        .collect();

    counts.sort_unstable();

    counts
}

fn ready(server: &str) -> bool {
    synapse_protocol::ready(server).is_ok()
}

fn settled(storage: &Storage, servers: &[&Server]) {
    until("the servers never got ready", || servers.iter().all(|server| ready(&server.base)));

    let counts: Vec<usize> = (0..servers.len()).map(|place| (PARTS + place) / servers.len()).collect();

    until("the parts never settled", || shares(storage) == counts);
}

fn at(base: &str, client: &Client) -> Client {
    let moved = Client::new(base, client.token()).unwrap();

    match client.identity() {
        Some(identity) => moved.with_identity(identity),
        None => moved,
    }
}

#[test]
fn every_server_answers_for_every_cluster() {
    let _turn = turn();
    let Some(storage) = postgres() else {
        return;
    };
    let (one, two) = (join(&storage), join(&storage));

    settled(&storage, &[&one, &two]);

    for number in 0..12 {
        let (here, there) = if number % 2 == 0 { (&one, &two) } else { (&two, &one) };
        let email = email();
        let owner = Client::new(&here.base, &cluster::create_token()).unwrap();

        owner.create_cluster(&credentials(&email)).unwrap();

        let again = Client::new(&there.base, &cluster::create_token()).unwrap();

        assert_eq!(status(again.create_cluster(&credentials(&email))), 409);

        let session = Client::new(&there.base, "").unwrap().sign_in(&credentials(&email)).unwrap().token;
        let signed = Client::new(&here.base, &session).unwrap();
        let key = signed.create_application(&NewApplication {
            name: "tests".into(),
            rules: Rules::default(),
        });
        let application = Client::new(&there.base, &key.unwrap().key).unwrap();

        let worker = node(&there.base, &cluster::join_token(owner.token()));
        let id = enroll(&worker, "node");
        let worker = at(&here.base, &worker);
        let link = Link::new(&there.base, worker.token(), worker.identity().unwrap()).unwrap();
        let content = vec![7; 700 << 10];
        let (task, sha) = submit(&at(&there.base, &owner), "job", &content);
        let assignment = link.next(&id).unwrap().unwrap();

        let attempt = Attempt {
            agent_id: id.clone(),
            id: assignment.attempt_id,
        };

        assert_eq!(assignment.task_id, task);
        assert!(worker.get_module(&sha).unwrap() == content && link.get_input(task, "in.txt").unwrap() == content);

        link.append_log(task, &id, attempt.id, 0, b"done".to_vec()).unwrap();
        link.put_output(task, &attempt, "out.bin", content.clone()).unwrap();
        finish(&worker, &id, &assignment).unwrap();

        for base in [&one.base, &two.base] {
            let owner = at(base, &owner);

            assert_eq!(owner.task(task).unwrap().task.status, "done");
            assert_eq!(owner.get_log(task).unwrap(), b"done");
            assert!(owner.get_output(task, "out.bin").unwrap() == content);
        }

        assert_ne!(status(application.nodes()), 401);
        assert_ne!(status(at(&here.base, &application).nodes()), 401);

        signed.revoke_application("tests").unwrap();

        assert_eq!(status(application.nodes()), 401);
        assert_eq!(status(at(&here.base, &application).nodes()), 401);

        signed.sign_out().unwrap();

        assert_eq!(status(at(&there.base, &signed).nodes()), 401);
        assert_eq!(status(Client::new(&there.base, "").unwrap().sign_in(&common::credentials("nobody@example.com"))), 401);
    }

    one.stop();
    two.stop();
}

/// What the agents of a test were given, what they finished and what they were refused.
#[derive(Default)]
struct Ledger {
    given: HashMap<(usize, u64), Vec<u64>>,
    finished: HashSet<(usize, u64)>,
    refused: HashMap<String, usize>,
}

impl Ledger {
    fn refuse(&mut self, call: &str, error: &anyhow::Error) {
        *self.refused.entry(format!("{call}: {error:#}")).or_default() += 1;
    }
}

fn already_ready(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Rejected>().is_some_and(|refusal| refusal.status == 409)
}

#[test]
fn no_task_is_given_twice_or_lost_while_servers_come_and_go() {
    const CLUSTERS: usize = 8;
    const TASKS: usize = 40;

    let _turn = turn();
    let Some(storage) = postgres() else {
        return;
    };
    let (one, two) = (join(&storage), join(&storage));

    settled(&storage, &[&one, &two]);

    let ledger: Arc<Mutex<Ledger>> = Arc::default();
    let over = Arc::new(AtomicBool::new(false));
    let bases = Arc::new(Mutex::new(vec![one.base.clone(), two.base.clone()]));
    let owners: Vec<Client> = (0..CLUSTERS).map(|_| admin(&one.base)).collect();
    let mut agents = Vec::new();

    for (cluster, owner) in owners.iter().enumerate() {
        for turn in 0..4 {
            let worker = node(&two.base, &cluster::join_token(owner.token()));
            let mut id = enroll(&worker, "node");
            let (ledger, over, bases) = (ledger.clone(), over.clone(), bases.clone());

            agents.push(thread::spawn(move || {
                let mut round = turn;

                while !over.load(Ordering::Relaxed) {
                    let base = {
                        let bases = bases.lock().unwrap();

                        bases[round % bases.len()].clone()
                    };

                    round += 1;

                    let worker = at(&base, &worker);

                    let assignment = match worker.next(&id) {
                        Ok(Some(assignment)) => assignment,
                        Ok(None) => continue,
                        Err(error) => {
                            ledger.lock().unwrap().refuse("next", &error);

                            let forgotten = error.downcast_ref::<Rejected>().is_some_and(|refusal| refusal.status == 404);

                            if let Some(registered) = forgotten.then(|| worker.register(&machine("node")).ok()).flatten() {
                                id = registered.agent_id;
                            }

                            thread::sleep(PAUSE);

                            continue;
                        }
                    };
                    let place = (cluster, assignment.task_id);

                    {
                        let mut ledger = ledger.lock().unwrap();

                        assert!(!ledger.finished.contains(&place), "{place:?} was given after its end");

                        ledger.given.entry(place).or_default().push(assignment.attempt_id);
                    }

                    thread::sleep(WORK);

                    match finish(&worker, &id, &assignment) {
                        Ok(()) => assert!(ledger.lock().unwrap().finished.insert(place), "{place:?} was finished twice"),
                        Err(error) => ledger.lock().unwrap().refuse("complete", &error),
                    }
                }
            }));
        }
    }

    let mut tasks = Vec::new();
    let mut third = None;
    let mut first = Some(one);

    for round in 0..TASKS {
        if round == TASKS / 4 {
            first.take().unwrap().kill();
            bases.lock().unwrap().remove(0);
        }

        if round == TASKS / 2 {
            let server = join(&storage);

            until("the third server never got ready", || ready(&server.base));
            bases.lock().unwrap().push(server.base.clone());
            third = Some(server);
        }

        for (cluster, owner) in owners.iter().enumerate() {
            let deadline = Instant::now() + PATIENCE;
            let owner = at(&two.base, owner);

            let sent = loop {
                let created = owner.put_module(b"module".to_vec()).and_then(|module| {
                    let created = owner.create_task(&synapse_protocol::NewTask {
                        input_names: Vec::new(),
                        request_key: Some(format!("round-{round}")),
                        ..common::spec(&format!("job-{round}"), &module.sha)
                    })?;

                    match owner.ready(created.task_id) {
                        Err(error) if !already_ready(&error) => Err(error),
                        _ => Ok(created),
                    }
                });

                match created {
                    Ok(created) => break created.task_id,
                    Err(error) => assert!(Instant::now() < deadline, "{error:#}"),
                }

                thread::sleep(PAUSE);
            };

            tasks.push((cluster, sent));
        }
    }

    let done = |(cluster, task): &(usize, u64)| {
        at(&two.base, &owners[*cluster]).task(*task).is_ok_and(|detail| detail.task.status == "done")
    };

    let deadline = Instant::now() + PATIENCE * 2;

    while !tasks.iter().all(done) {
        if Instant::now() >= deadline {
            let ledger = ledger.lock().unwrap();

            for place in tasks.iter().filter(|place| !done(place)) {
                let detail = at(&two.base, &owners[place.0]).task(place.1);
                let shown = detail.map_or_else(|error| format!("{error:#}"), |detail| serde_json::to_string(&detail).unwrap());

                eprintln!("{place:?} given {:?}, finished {}: {shown}", ledger.given.get(place), ledger.finished.contains(place));
            }

            panic!("tasks did not end; refused: {:#?}", ledger.refused);
        }

        thread::sleep(PAUSE);
    }

    over.store(true, Ordering::Relaxed);

    for agent in agents {
        agent.join().unwrap();
    }

    let ledger = ledger.lock().unwrap();

    for (place, attempts) in &ledger.given {
        let different: HashSet<&u64> = attempts.iter().collect();

        assert_eq!(different.len(), attempts.len(), "{place:?} was given twice for one attempt");
    }

    let numbers: HashSet<&(usize, u64)> = tasks.iter().collect();

    assert_eq!(numbers.len(), tasks.len(), "a number was used twice");

    settled(&storage, &[&two, third.as_ref().unwrap()]);
    two.stop();
    third.unwrap().stop();

    let saved = query(&storage, "SELECT count(*)::text FROM tasks WHERE status = 'done'");

    assert_eq!(saved, [tasks.len().to_string()]);
}

#[test]
fn a_part_whose_connection_ended_is_taken_again() {
    let _turn = turn();
    let Some(Storage::Postgres(url)) = postgres() else {
        return;
    };
    let direct = Storage::Postgres(url.clone());
    let door = Door::open(&url);
    let (one, two) = (join(&Storage::Postgres(door.address(&url))), join(&direct));

    settled(&direct, &[&one, &two]);

    let owners: Vec<Client> = (0..8).map(|_| admin(&one.base)).collect();

    door.close();
    until("the other server never took the parts", || shares(&direct) == [PARTS]);

    for owner in &owners {
        let owner = at(&two.base, owner);

        submit(&owner, "job", b"module");

        assert_eq!(owner.job_counts("job").unwrap().total, 1);
    }

    assert!(!ready(&one.base));

    door.reopen();
    settled(&direct, &[&one, &two]);

    for owner in &owners {
        assert_eq!(at(&one.base, owner).job_counts("job").unwrap().total, 1);
    }

    one.stop();
    two.stop();
}

#[test]
fn a_server_that_runs_alone_and_those_that_share_never_run_together() {
    let _turn = turn();
    let Some(storage) = postgres() else {
        return;
    };
    let alone = || Server::start(storage.clone(), limits());
    let first = alone();
    let owner = admin(&first.base);
    let (task, _) = submit(&owner, "job", b"module");
    let shared = join(&storage);

    thread::sleep(Duration::from_secs(3));

    assert!(ready(&first.base) && !ready(&shared.base));

    first.stop();
    settled(&storage, &[&shared]);

    assert_eq!(at(&shared.base, &owner).task(task).unwrap().task.status, "pending");

    let (later, _) = submit(&at(&shared.base, &owner), "later", b"module");
    let last = alone();

    thread::sleep(Duration::from_secs(3));

    assert!(ready(&shared.base) && !ready(&last.base));

    shared.stop();
    until("the server that runs alone never got ready", || ready(&last.base));

    for task in [task, later] {
        assert_eq!(at(&last.base, &owner).task(task).unwrap().task.status, "pending");
    }

    last.stop();
}

#[test]
fn only_postgresql_can_have_several_servers() {
    let options = Options {
        peer_address: Some("http://127.0.0.1:1".into()),
        ..Options::default()
    };

    assert!(Server::with(options).wait().unwrap_err().to_string().contains("PostgreSQL"));
}
