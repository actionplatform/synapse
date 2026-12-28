mod common;

use common::{admin, agent, database, enroll, finish, joined, machine, reason, sized, start, status, Server};
use synapse_protocol::{Client, NewTask, RegisterRequest, Usage};
use synapse_server::Limits;

fn queue(owner: &Client, task: &NewTask) -> u64 {
    let id = owner.create_task(task).unwrap().task_id;

    owner.ready(id).unwrap();

    id
}

#[test]
fn a_task_goes_only_to_a_node_with_enough_memory() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (small, small_id) = agent(&base, &owner);
    let big = RegisterRequest {
        memory_mb: 8192,
        ..machine("big")
    };
    let (big, big_id) = joined(&base, &owner, &big);

    let heavy = queue(&owner, &sized(&owner, "job", 4096));
    let light = queue(&owner, &sized(&owner, "job", 512));

    assert_eq!(small.next(&small_id).unwrap().unwrap().task_id, light);
    assert_eq!(big.next(&big_id).unwrap().unwrap().task_id, heavy);
}

#[test]
fn running_tasks_reserve_the_memory_of_their_node() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    let first = queue(&owner, &sized(&owner, "job", 700));
    let second = queue(&owner, &sized(&owner, "job", 700));
    let third = queue(&owner, &sized(&owner, "job", 300));

    let running = worker.next(&id).unwrap().unwrap();

    assert_eq!(running.task_id, first);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, third);

    finish(&worker, &id, &running).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, second);
}

#[test]
fn a_task_that_no_node_can_run_is_refused() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let heavy = sized(&owner, "job", 4096);

    assert_eq!(status(owner.create_task(&heavy)), 200);

    agent(&base, &owner);

    assert_eq!(status(owner.create_task(&heavy)), 422);
    assert!(reason(owner.create_task(&heavy)).contains("memory"));

    let labelled = NewTask {
        runs_on: vec!["gpu".into()],
        ..sized(&owner, "job", 1)
    };

    assert!(reason(owner.create_task(&labelled)).ends_with("accepts this task: the label gpu is missing"));

    let waiting = NewTask {
        wait_for_node: true,
        ..heavy.clone()
    };

    assert_eq!(status(owner.create_task(&waiting)), 200);
    assert_eq!(owner.job("job").unwrap().total, 2);

    let sha = stranger.put_module(b"module".to_vec()).unwrap().sha;

    assert_eq!(
        status(stranger.create_task(&NewTask {
            module_sha: sha,
            ..heavy
        })),
        200
    );
}

#[test]
fn the_memory_of_one_node_must_hold_the_task_together_with_its_labels() {
    let base = start(Limits::default());
    let owner = admin(&base);

    joined(
        &base,
        &owner,
        &RegisterRequest {
            memory_mb: 8192,
            ..machine("big")
        },
    );
    joined(
        &base,
        &owner,
        &RegisterRequest {
            labels: vec!["gpu".into()],
            ..machine("gpu")
        },
    );

    let task = NewTask {
        runs_on: vec!["gpu".into()],
        ..sized(&owner, "job", 4096)
    };

    assert!(reason(owner.create_task(&task)).contains("memory"));
}

#[test]
fn a_restarted_server_waits_for_its_nodes_to_come_back() {
    let database = database();

    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let (worker, _) = agent(&server.base, &owner);
    let heavy = sized(&owner, "job", 4096);

    assert_eq!(status(owner.create_task(&heavy)), 422);
    server.stop();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());

    enroll(&worker, "node");

    assert_eq!(status(owner.create_task(&heavy)), 200);
    server.stop();
}

fn cpus(owner: &Client, job: &str, cpu_millis: u64) -> NewTask {
    NewTask {
        cpu_millis,
        ..sized(owner, job, 1)
    }
}

fn usage(cpu_percent: f32, memory_used_mb: u64) -> Usage {
    Usage {
        cpu_percent: Some(cpu_percent),
        memory_used_mb,
        memory_total_mb: 1024,
        slots: 2,
        ..Usage::default()
    }
}

#[test]
fn running_tasks_reserve_the_cpus_of_their_node() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let double = RegisterRequest {
        cpus: 2,
        ..machine("double")
    };
    let (worker, id) = joined(&base, &owner, &double);

    let first = queue(&owner, &cpus(&owner, "job", 1500));
    let second = queue(&owner, &cpus(&owner, "job", 1000));
    let third = queue(&owner, &cpus(&owner, "job", 500));

    let running = worker.next(&id).unwrap().unwrap();

    assert_eq!(running.task_id, first);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, third);

    finish(&worker, &id, &running).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, second);
    assert!(reason(owner.create_task(&cpus(&owner, "job", 2001))).contains("CPUs"));
}

#[test]
fn a_busy_machine_leaves_the_task_to_one_with_room() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (busy, busy_id) = agent(&base, &owner);
    let (calm, calm_id) = agent(&base, &owner);

    busy.report_usage(&busy_id, &usage(10.0, 1000)).unwrap();
    calm.report_usage(&calm_id, &usage(10.0, 100)).unwrap();

    let heavy = queue(&owner, &sized(&owner, "job", 512));
    let light = queue(&owner, &sized(&owner, "job", 0));

    assert_eq!(busy.next(&busy_id).unwrap().unwrap().task_id, light);
    assert_eq!(calm.next(&calm_id).unwrap().unwrap().task_id, heavy);
}

#[test]
fn a_busy_machine_takes_the_task_when_no_other_has_room() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let (other, other_id) = agent(&base, &owner);

    worker.report_usage(&id, &usage(100.0, 1000)).unwrap();
    other.report_usage(&other_id, &usage(100.0, 1000)).unwrap();

    let task = queue(&owner, &cpus(&owner, "job", 500));

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, task);
}

#[test]
fn a_machine_that_cannot_tell_its_cpu_use_still_counts_as_having_room() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (busy, busy_id) = agent(&base, &owner);
    let (phone, phone_id) = agent(&base, &owner);
    let silent = Usage {
        cpu_percent: None,
        ..usage(0.0, 100)
    };

    busy.report_usage(&busy_id, &usage(100.0, 100)).unwrap();
    phone.report_usage(&phone_id, &silent).unwrap();

    let task = queue(&owner, &cpus(&owner, "job", 500));

    assert_eq!(phone.next(&phone_id).unwrap().unwrap().task_id, task);
}

fn roomy(owner: &Client, disk_mb: u64) -> NewTask {
    NewTask {
        disk_mb,
        ..sized(owner, "job", 1)
    }
}

fn disk(disk_free_mb: u64) -> Usage {
    Usage {
        disk_free_mb: Some(disk_free_mb),
        disk_total_mb: Some(1000),
        ..usage(1.0, 1)
    }
}

#[test]
fn a_task_waits_for_the_free_disk_it_asks_for() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    let large = queue(&owner, &roomy(&owner, 600));
    let lacks = || owner.task(large).unwrap().nodes[0].lacks.clone();

    assert_eq!(lacks(), ["disk: 600 MB asked, and the node does not report its free disk"]);

    worker.report_usage(&id, &disk(500)).unwrap();

    let small = queue(&owner, &roomy(&owner, 400));

    assert_eq!(lacks(), ["disk: 600 MB asked, 500 MB free and not reserved"]);
    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, small);

    worker.report_usage(&id, &disk(900)).unwrap();

    assert_eq!(lacks(), ["disk: 600 MB asked, 500 MB free and not reserved"]);

    worker.report_usage(&id, &disk(1000)).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, large);
    assert!(reason(owner.create_task(&roomy(&owner, 1001))).contains("disk"));
}

fn picky(owner: &Client, avoid: &[&str], tolerates: &[&str]) -> NewTask {
    let texts = |list: &[&str]| list.iter().map(|text| text.to_string()).collect();

    NewTask {
        avoid: texts(avoid),
        tolerates: texts(tolerates),
        ..sized(owner, "job", 1)
    }
}

#[test]
fn a_task_avoids_labels_and_names_and_asks_for_a_node() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let labelled = RegisterRequest {
        labels: vec!["old".into()],
        ..machine("first")
    };
    let (first, first_id) = joined(&base, &owner, &labelled);
    let (second, second_id) = joined(&base, &owner, &machine("second"));

    let away = queue(&owner, &picky(&owner, &["old"], &[]));
    let away_by_name = queue(&owner, &picky(&owner, &["node:first"], &[]));
    let named = queue(
        &owner,
        &NewTask {
            runs_on: vec!["node:first".into()],
            ..sized(&owner, "job", 1)
        },
    );

    assert_eq!(first.next(&first_id).unwrap().unwrap().task_id, named);
    assert_eq!(second.next(&second_id).unwrap().unwrap().task_id, away);
    assert_eq!(second.next(&second_id).unwrap().unwrap().task_id, away_by_name);

    let refused = reason(owner.create_task(&picky(&owner, &["node:first", "node:second"], &[])));

    assert!(
        refused.ends_with("on first, the task avoids the label node:first; on second, the task avoids the label node:second"),
        "{refused}"
    );
}

#[test]
fn a_tainted_node_runs_only_the_tasks_that_tolerate_it() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let tainted = RegisterRequest {
        taints: vec!["gpu".into()],
        ..machine("tainted")
    };
    let (worker, id) = joined(&base, &owner, &tainted);

    let refused = reason(owner.create_task(&picky(&owner, &[], &[])));

    assert!(refused.ends_with("the task does not tolerate the taint gpu"), "{refused}");

    let task = queue(&owner, &picky(&owner, &[], &["gpu"]));

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, task);
    assert_eq!(owner.nodes().unwrap()[0].taints, ["gpu"]);
}

#[test]
fn a_node_on_battery_waits_for_power() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let laptop = RegisterRequest {
        taints: vec!["on-battery".into()],
        on_battery: Some(true),
        ..machine("laptop")
    };
    let (worker, id) = joined(&base, &owner, &laptop);

    let waiting = queue(&owner, &picky(&owner, &[], &[]));
    let tolerant = queue(&owner, &picky(&owner, &[], &["on-battery"]));

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, tolerant);

    let plugged = Usage {
        on_battery: Some(false),
        ..usage(1.0, 1)
    };

    worker.report_usage(&id, &plugged).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, waiting);
}

#[test]
fn a_drained_node_finishes_its_tasks_and_takes_no_new_one() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let key = worker.identity().unwrap().public_key();

    let first = queue(&owner, &sized(&owner, "job", 1));
    let running = worker.next(&id).unwrap().unwrap();

    owner.drain(&key[..12]).unwrap();

    let second = queue(&owner, &sized(&owner, "job", 1));

    finish(&worker, &id, &running).unwrap();

    let waiting = owner.task(second).unwrap();

    assert_eq!(waiting.nodes[0].lacks, ["a resume: the node is drained"]);
    assert!(owner.nodes().unwrap()[0].drained);
    assert_eq!(owner.job("job").unwrap().done, 1);
    assert_eq!(running.task_id, first);

    let again = worker.register(&machine("again")).unwrap().agent_id;

    assert!(owner.nodes().unwrap().iter().all(|node| node.drained));
    assert_eq!(status(worker.drain(&key)), 403);
    assert_eq!(status(admin(&base).drain(&key)), 404);

    owner.resume(&key[..12]).unwrap();

    assert_eq!(worker.next(&again).unwrap().unwrap().task_id, second);
}
