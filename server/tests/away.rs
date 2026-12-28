mod common;

use std::thread::sleep;
use std::time::Duration;

use common::{admin, agent, database, finish, spec, status, Server};
use reqwest::blocking::Client as Http;
use synapse_protocol::application::{NewApplication, Rules};
use synapse_protocol::{Client, NewTask};
use synapse_server::Limits;

const LOG: &[u8] = b"first\nsecond\n";

fn at(server: &Server, client: &Client) -> Client {
    Client::new(&server.base, client.token()).unwrap()
}

fn read(server: &Server, client: &Client, path: &str) -> (u16, String) {
    let response = Http::new().get(format!("{}{path}", server.base)).bearer_auth(client.token()).send().unwrap();

    (response.status().as_u16(), response.text().unwrap())
}

fn command(job: &str) -> NewTask {
    NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        request_key: Some(format!("key of {job}")),
        ..spec(job, "")
    }
}

/// Sends a task and ends it with a file and a log.
fn run(server: &Server, owner: &Client, sender: &Client, job: &str) -> u64 {
    let (worker, id) = agent(&server.base, owner);
    let task = sender.create_task(&command(job)).unwrap().task_id;

    sender.ready(task).unwrap();

    let assignment = worker.next(&id).unwrap().unwrap();

    worker.put_output(task, None, "out.txt", b"result".to_vec()).unwrap();
    worker.put_output(task, None, "output.log", LOG.to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();
    worker.leave(&id).unwrap();

    task
}

fn paths(task: u64) -> Vec<String> {
    vec![
        "/v1/jobs".into(),
        "/v1/jobs/job".into(),
        "/v1/history/job/tasks".into(),
        format!("/v1/history/job/tasks/{task}"),
        format!("/v1/history/job/tasks/{task}/log?bytes=8"),
        format!("/v1/tasks/{task}"),
        format!("/v1/tasks/{task}/log"),
        format!("/v1/tasks/{task}/outputs/out.txt"),
    ]
}

#[test]
fn a_finished_job_answers_the_same_after_a_restart() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let task = run(&server, &owner, &owner, "job");
    let before: Vec<_> = paths(task).iter().map(|path| read(&server, &owner, path)).collect();
    let used = owner.cluster().unwrap().storage_bytes;

    assert!(before.iter().all(|(status, _)| *status == 200), "{before:?}");
    server.stop();

    for (path, before) in paths(task).iter().zip(&before) {
        let server = Server::start(database.clone(), Limits::default());

        assert!(at(&server, &owner).cluster().unwrap().storage_bytes.abs_diff(used) < 1024);
        assert_eq!(&read(&server, &owner, path), before, "{path}");
        server.stop();
    }
}

#[test]
fn a_finished_job_takes_requests_after_a_restart() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);

    let keys = ["ci", "bot"].map(|name| {
        let request = NewApplication {
            name: name.into(),
            rules: Rules::default(),
        };

        owner.create_application(&request).unwrap().key
    });
    let ci = Client::new(&server.base, &keys[0]).unwrap();

    let task = run(&server, &owner, &owner, "job");
    let sent = run(&server, &owner, &ci, "sent");

    server.stop();

    let server = Server::start(database.clone(), Limits::default());
    let owner = at(&server, &owner);
    let [ci, bot] = keys.map(|key| Client::new(&server.base, &key).unwrap());

    let repeated = owner.create_task(&command("job")).unwrap();

    assert_eq!((repeated.task_id, repeated.repeated), (task, true));
    assert_eq!(status(bot.get_log(sent)), 404);
    assert_eq!(ci.get_log(sent).unwrap(), LOG);
    assert_eq!(status(ci.get_log(task)), 404);
    assert_eq!(status(owner.get_log(sent + 1)), 404);

    server.stop();

    let server = Server::start(database.clone(), Limits::default());
    let owner = at(&server, &owner);
    let other = NewTask {
        request_key: None,
        ..command("job")
    };
    let added = owner.create_task(&other).unwrap().task_id;
    let job = owner.job("job").unwrap();

    assert_eq!((added, job.total, job.done, job.staging), (sent + 1, 2, 1, 1));
    assert!(owner.free_job("sent").unwrap().freed_bytes > 0);
    assert_eq!(status(owner.get_output(sent, "out.txt")), 404);
    assert_eq!(owner.get_log(sent).unwrap(), LOG);

    server.stop();

    let server = Server::start(database, Limits::default());

    assert_eq!(status(at(&server, &owner).get_output(sent, "out.txt")), 404);
    server.stop();
}

#[test]
fn a_job_that_left_the_memory_of_a_server_that_goes_on_is_read_again() {
    let limits = Limits {
        rest: Duration::ZERO,
        ..Limits::default()
    };
    let server = Server::start(database(), limits);
    let owner = admin(&server.base);
    let task = run(&server, &owner, &owner, "job");
    let used = owner.cluster().unwrap().storage_bytes;

    sleep(Duration::from_secs(3));

    assert_eq!(owner.cluster().unwrap().storage_bytes, used);
    assert_eq!(owner.get_log(task).unwrap(), LOG);
    assert_eq!(owner.get_output(task, "out.txt").unwrap(), b"result");
    assert_eq!(owner.job("job").unwrap().done, 1);
    assert_eq!(owner.create_task(&command("job")).unwrap().task_id, task);

    server.stop();
}
