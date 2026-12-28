mod common;

use std::thread;
use std::time::{Duration, Instant};

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, database, Server};
use synapse_server::{Limits, Options};

const SOON: Duration = Duration::from_millis(500);

#[test]
fn a_real_node_finishes_its_task_once_across_a_restart() {
    for graceful in [true, false] {
        let options = Options {
            storage: database(),
            ..Options::default()
        };
        let storage = options.storage.clone();
        let server = Server::with(options);
        let base = server.base.clone();
        let owner = admin(&base);
        let _machine = Machine::start(&base, &owner);
        let task = send(&owner, &shell("job", "sleep 4 && echo end"));

        wait(&owner, "job", |job| job.running == 1);
        thread::sleep(SOON);

        if graceful {
            server.stop();
        } else {
            server.kill();
        }

        let options = Options {
            storage,
            ..Options::default()
        };
        let server = Server::at(base.trim_start_matches("http://"), options);
        let job = wait(&owner, "job", ended);

        assert_eq!((job.done, job.tasks[0].attempts), (1, 1), "{job:?}");
        assert!(String::from_utf8(owner.get_log(task).unwrap()).unwrap().contains("end"));

        server.stop();
    }
}

#[test]
fn a_stop_answers_the_nodes_that_wait() {
    let server = Server::start(database(), Limits::default());
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let waiting = thread::spawn(move || worker.next(&id));

    thread::sleep(SOON);

    let started = Instant::now();

    server.stop();

    assert!(waiting.join().unwrap().unwrap().is_none());
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}
