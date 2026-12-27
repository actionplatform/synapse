mod common;

use common::{admin, agent, finish, start, status, submit};
use synapse_protocol::{Client, NewTask};
use synapse_server::Limits;

fn command(owner: &Client) -> u64 {
    let (_, sha) = submit(owner, "setup", b"payload");
    let spec = NewTask {
        command: Some("true".into()),
        input_names: Vec::new(),
        ..common::spec("job", &sha)
    };
    let task = owner.create_task(&spec).unwrap().task_id;

    owner.ready(task).unwrap();

    task
}

#[test]
fn only_the_lease_holder_writes_and_only_the_cluster_reads() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let task = command(&owner);
    let (worker, id) = agent(&base, &owner);
    let (other, other_id) = agent(&base, &owner);
    let (intruder, intruder_id) = agent(&base, &stranger);

    let assignment = std::iter::from_fn(|| worker.next(&id).unwrap())
        .find(|assignment| assignment.task_id == task)
        .unwrap();
    let attempt = assignment.attempt_id;

    worker.append_log(task, &id, attempt, 0, b"first ".to_vec()).unwrap();
    worker.append_log(task, &id, attempt, 6, b"second".to_vec()).unwrap();

    assert_eq!(owner.get_log(task).unwrap(), b"first second");
    assert!(owner.job("job").unwrap().tasks[0].log);
    assert_eq!(status(stranger.get_log(task)), 404);
    assert_eq!(status(other.append_log(task, &other_id, attempt, 12, b"x".to_vec())), 409);
    assert_eq!(status(other.append_log(task, &id, attempt, 12, b"x".to_vec())), 403);
    assert_eq!(status(intruder.append_log(task, &intruder_id, attempt, 12, b"x".to_vec())), 404);
    assert_eq!(status(worker.append_log(task, &id, attempt + 1, 12, b"x".to_vec())), 409);
    assert_eq!(status(worker.get_log(task)), 403);

    worker.put_output(task, None, "output.log", b"the whole output".to_vec()).unwrap();
    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(owner.get_log(task).unwrap(), b"the whole output");
    assert_eq!(status(worker.append_log(task, &id, attempt, 12, b"x".to_vec())), 409);
}
