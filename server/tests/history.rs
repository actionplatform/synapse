mod common;

use common::{admin, agent, database, finish, spec, start, submit, Server};
use reqwest::blocking::Client as Http;
use serde_json::Value;
use synapse_protocol::{Client, NewTask};
use synapse_server::Limits;

fn get(base: &str, client: &Client, path: &str) -> (u16, Value) {
    let response = Http::new().get(format!("{base}{path}")).bearer_auth(client.token()).send().unwrap();
    let status = response.status().as_u16();

    (status, response.json().unwrap_or_default())
}

fn command(job: &str) -> NewTask {
    NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        ..spec(job, "")
    }
}

fn queue(owner: &Client, job: &str) -> u64 {
    let task = owner.create_task(&command(job)).unwrap().task_id;
    owner.ready(task).unwrap();

    task
}

#[test]
fn jobs_tasks_and_logs_are_read_in_parts() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    let (done, _) = submit(&owner, "done-job", b"one");
    let assignment = worker.next(&id).unwrap().unwrap();
    worker.put_output(done, None, "output.log", b"first\nsecond\n".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    let first = queue(&owner, "shards");
    queue(&owner, "shards");
    queue(&owner, "shards");
    worker.next(&id).unwrap().unwrap();

    let (_, page) = get(&base, &owner, "/v1/history?limit=1");

    assert_eq!(page["total"], 2);
    assert_eq!(page["items"][0]["id"], "shards");
    assert_eq!(page["items"][0]["status"], "running");
    assert_eq!(page["items"][0]["command"], "true");
    assert_eq!(page["items"][0]["nodes"], serde_json::json!(["node"]));
    assert!(page["items"][0].get("request_key").is_none());
    assert_eq!((page["items"][0]["running"].as_u64(), page["items"][0]["queued"].as_u64()), (Some(1), Some(2)));

    let cursor = page["next_cursor"].as_str().unwrap();
    let (_, older) = get(&base, &owner, &format!("/v1/history?limit=1&cursor={cursor}"));

    assert_eq!((older["items"][0]["id"].as_str(), older["next_cursor"].is_null()), (Some("done-job"), true));
    assert_eq!(get(&base, &owner, "/v1/history?node=node").1["items"].as_array().unwrap().len(), 2);
    assert_eq!(get(&base, &owner, "/v1/history?node=other").1["items"].as_array().unwrap().len(), 0);

    let (_, tasks) = get(&base, &owner, "/v1/history/shards/tasks?limit=2");
    let after = tasks["next_cursor"].as_u64().unwrap();

    assert_eq!(tasks["items"][0]["agent"], "node");
    assert_eq!(get(&base, &owner, &format!("/v1/history/shards/tasks?cursor={after}")).1["items"].as_array().unwrap().len(), 1);
    assert_eq!(get(&base, &owner, "/v1/history/shards/tasks?status=queued").1["items"].as_array().unwrap().len(), 2);
    assert_eq!(get(&base, &owner, &format!("/v1/history/shards/tasks/{first}")).1["status"], "running");

    let (_, log) = get(&base, &owner, &format!("/v1/history/done-job/tasks/{done}/log?bytes=8"));

    assert_eq!((log["text"].as_str(), log["start"].as_u64()), (Some("second\n"), Some(6)));
    assert_eq!(get(&base, &owner, &format!("/v1/history/shards/tasks/{done}/log")).0, 404);
    assert_eq!(get(&base, &owner, "/v1/history/missing").0, 404);
    assert_eq!(get(&base, &admin(&base), "/v1/history").1["total"], 0);
    assert_eq!(get(&base, &admin(&base), "/v1/history/done-job").0, 404);
}

#[test]
fn the_history_keeps_its_order_and_times_after_a_restart() {
    let database = database();

    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);

    queue(&owner, "older");
    let assignment = worker.next(&id).unwrap().unwrap();
    finish(&worker, &id, &assignment).unwrap();
    queue(&owner, "newer");

    let (_, before) = get(&server.base, &owner, "/v1/history");

    server.stop();

    let server = Server::start(database, Limits::default());
    let (_, after) = get(&server.base, &owner, "/v1/history");

    assert_eq!(after["items"], before["items"]);
}
