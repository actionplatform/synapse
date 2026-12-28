mod common;

use std::thread;

use common::{admin, agent, database, finish, spec, status, submit, Server};
use synapse_protocol::Client;
use synapse_server::Limits;

const CLUSTERS: usize = 6;
const TASKS: usize = 10;

#[test]
fn clusters_that_work_at_once_keep_everything_across_a_restart() {
    let storage = database();
    let server = Server::start(storage.clone(), Limits::default());
    let base = server.base.clone();

    let owners: Vec<Client> = thread::scope(|scope| {
        let threads: Vec<_> = (0..CLUSTERS)
            .map(|number| {
                let base = &base;

                scope.spawn(move || {
                    let owner = admin(base);
                    let (worker, id) = agent(base, &owner);

                    for task in 0..TASKS {
                        submit(&owner, "job", format!("input {number} {task}").as_bytes());
                    }

                    for _ in 0..TASKS / 2 {
                        let assignment = worker.next(&id).unwrap().unwrap();

                        finish(&worker, &id, &assignment).unwrap();
                    }

                    owner
                })
            })
            .collect();

        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });

    server.stop();

    let server = Server::start(storage, Limits::default());

    for (number, owner) in owners.iter().enumerate() {
        let owner = Client::new(&server.base, owner.token()).unwrap();
        let job = owner.job("job").unwrap();

        assert_eq!((job.total, job.done), (TASKS, TASKS / 2));

        for task in &job.tasks {
            let input = format!("input {number} {}", task.task_id - 1);

            let kept = owner.get_input(task.task_id, "in.txt");

            match task.status.as_str() {
                "done" => assert_eq!(status(kept), 404),
                _ => assert_eq!(kept.unwrap(), input.as_bytes()),
            }
        }
    }

    server.stop();
}

#[test]
fn clusters_that_work_at_once_share_the_task_limit_of_the_server() {
    let limits = Limits {
        total_tasks: 2 * TASKS,
        ..Limits::default()
    };
    let server = Server::start(database(), limits);
    let base = &server.base;

    let created: usize = thread::scope(|scope| {
        let threads: Vec<_> = (0..CLUSTERS)
            .map(|_| {
                scope.spawn(move || {
                    let owner = admin(base);
                    let sha = owner.put_module(b"module".to_vec()).unwrap().sha;

                    (0..TASKS).filter(|_| owner.create_task(&spec("job", &sha)).is_ok()).count()
                })
            })
            .collect();

        threads.into_iter().map(|thread| thread.join().unwrap()).sum()
    });

    assert_eq!(created, 2 * TASKS);

    server.stop();
}
