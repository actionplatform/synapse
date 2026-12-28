mod common;

use std::time::{Duration, Instant};

use common::{admin, agent, database, enroll, report, start, status, submit, Server, BEAT};
use synapse_protocol::translation::{Format, NewTranslation};
use synapse_protocol::workflow::{NewStage, NewWorkflow, When, WorkflowInfo};
use synapse_protocol::Client;
use synapse_server::Limits;

fn stage(name: &str, needs: &[&str]) -> NewStage {
    NewStage {
        name: name.into(),
        needs: needs.iter().map(|need| need.to_string()).collect(),
        command: format!("echo {name}"),
        shards: 1,
        timeout_secs: 60,
        ..NewStage::default()
    }
}

fn send(owner: &Client, stages: Vec<NewStage>) -> String {
    owner
        .create_workflow(&NewWorkflow {
            stages,
            ..NewWorkflow::default()
        })
        .unwrap()
        .id
}

fn states(info: &WorkflowInfo) -> Vec<&str> {
    info.stages.iter().map(|stage| stage.state.as_str()).collect()
}

fn work(worker: &Client, id: &str, completed: bool) -> String {
    let assignment = worker.next(id).unwrap().unwrap();

    report(worker, id, &assignment, completed).unwrap();

    assignment.command.unwrap()
}

#[test]
fn the_server_runs_the_stages_in_order_without_the_client() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let workflow = send(
        &owner,
        vec![
            stage("deploy", &["test"]),
            stage("build", &[]),
            NewStage {
                shards: 2,
                ..stage("test", &["build"])
            },
        ],
    );

    assert_eq!(states(&owner.workflow(&workflow).unwrap()), ["waiting", "queued", "waiting"]);
    assert_eq!(work(&worker, &id, true), "echo build");

    let first = worker.next(&id).unwrap().unwrap();

    assert_eq!(first.command.as_deref(), Some("echo test"));
    assert_eq!((first.env["SYNAPSE_SHARD"].as_str(), first.env["SYNAPSE_SHARDS"].as_str()), ("1", "2"));
    assert_eq!(states(&owner.workflow(&workflow).unwrap()), ["waiting", "done", "running"]);

    report(&worker, &id, &first, true).unwrap();

    assert_eq!(owner.workflow(&workflow).unwrap().stages[2].shards_done, 1);
    assert_eq!(work(&worker, &id, true), "echo test");
    assert_eq!(work(&worker, &id, true), "echo deploy");

    let info = owner.workflow(&workflow).unwrap();

    assert_eq!((info.status.as_str(), info.finished_ms.is_some()), ("done", true));
    assert_eq!(owner.job(info.stages[0].job_id.as_deref().unwrap()).unwrap().done, 1);
    assert_eq!(owner.workflows().unwrap()[0].settled, 3);
}

#[test]
fn a_stage_goes_on_when_the_node_of_its_task_is_revoked() {
    let base = start(Limits {
        retry_delay: Duration::ZERO,
        ..Limits::default()
    });
    let owner = admin(&base);
    let (first, first_id) = agent(&base, &owner);
    let (second, second_id) = agent(&base, &owner);
    let workflow = send(&owner, vec![stage("build", &[]), stage("deploy", &["build"])]);
    let assignment = first.next(&first_id).unwrap().unwrap();

    owner.revoke(&first.identity().unwrap().public_key()).unwrap();

    let refused = report(&first, &first_id, &assignment, true).unwrap_err();

    assert!(synapse_protocol::revoked(&refused), "{refused:#}");
    assert!(synapse_protocol::revoked(&first.register(&common::machine("node")).unwrap_err()));

    let info = owner.workflow(&workflow).unwrap();

    assert_eq!((info.status.as_str(), states(&info)[1]), ("running", "waiting"));
    assert_eq!(work(&second, &second_id, true), "echo build");
    assert_eq!(work(&second, &second_id, true), "echo deploy");
    assert_eq!(owner.workflow(&workflow).unwrap().status, "done");
}

#[test]
fn a_failure_skips_what_needs_it_and_runs_its_handler() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let alert = NewStage {
        when: When::Failure,
        ..stage("alert", &["deploy"])
    };
    let workflow = send(&owner, vec![stage("build", &[]), stage("deploy", &["build"]), alert, stage("docs", &[])]);

    assert_eq!(work(&worker, &id, false), "echo build");

    let info = owner.workflow(&workflow).unwrap();

    assert_eq!(states(&info), ["failed", "skipped", "queued", "queued"]);
    assert_eq!(info.stages[0].reason.as_deref(), Some("Trapped"));

    work(&worker, &id, true);
    work(&worker, &id, true);

    let info = owner.workflow(&workflow).unwrap();

    assert_eq!((states(&info), info.status.as_str()), (vec!["failed", "skipped", "done", "done"], "failed"));
}

#[test]
fn a_stage_with_retries_fails_only_after_the_last_one() {
    let base = start(Limits {
        retry_delay: Duration::ZERO,
        ..Limits::default()
    });
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let workflow = send(
        &owner,
        vec![
            NewStage {
                retries: Some(1),
                ..stage("build", &[])
            },
            stage("deploy", &["build"]),
        ],
    );

    work(&worker, &id, false);

    assert_eq!(states(&owner.workflow(&workflow).unwrap())[1], "waiting");

    work(&worker, &id, true);

    assert_eq!(work(&worker, &id, true), "echo deploy");
    assert_eq!(owner.workflow(&workflow).unwrap().status, "done");
}

#[test]
fn outputs_reach_the_next_stage() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let build = NewStage {
        groups: vec!["build".into()],
        reports: true,
        ..stage("build", &[])
    };

    send(&owner, vec![build, stage("deploy", &["build"])]);

    let assignment = worker.next(&id).unwrap().unwrap();

    worker.put_output(assignment.task_id, None, "output.log", b"::synapse-output::tag::djE=\n".to_vec()).unwrap();
    report(&worker, &id, &assignment, true).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().env["SYNAPSE_OUTPUT_build_tag"], "v1");
}

#[test]
fn a_cancelled_workflow_gives_up_its_tasks() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let clean = NewStage {
        when: When::Always,
        ..stage("clean", &["build"])
    };
    let workflow = send(&owner, vec![stage("build", &[]), stage("lint", &[]), clean]);
    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(status(admin(&base).cancel_workflow(&workflow)), 404);
    assert_eq!(status(worker.cancel_workflow(&workflow)), 403);

    owner.cancel_workflow(&workflow).unwrap();

    let info = owner.workflow(&workflow).unwrap();

    assert_eq!((states(&info), info.status.as_str()), (vec!["cancelled"; 3], "cancelled"));
    assert_eq!(status(worker.heartbeat(assignment.task_id, &id, assignment.attempt_id, BEAT)), 409);
    assert_eq!(status(report(&worker, &id, &assignment, true)), 409);
    assert_eq!(status(owner.cancel_workflow(&workflow)), 409);

    submit(&owner, "next", b"module");

    assert!(worker.next(&id).unwrap().unwrap().command.is_none());
}

#[test]
fn a_workflow_no_node_can_run_is_refused_whole() {
    let base = start(Limits::default());
    let owner = admin(&base);

    agent(&base, &owner);

    let gpu = NewStage {
        runs_on: vec!["gpu".into()],
        ..stage("train", &["build"])
    };
    let error = owner
        .create_workflow(&NewWorkflow {
            stages: vec![stage("build", &[]), gpu],
            ..NewWorkflow::default()
        })
        .unwrap_err()
        .to_string();

    assert!(error.contains("422") && error.contains("stage train: no node"), "{error}");
    assert!(owner.workflows().unwrap().is_empty());
    assert_eq!(
        status(owner.create_workflow(&NewWorkflow {
            stages: vec![stage("a", &["a"])],
            ..NewWorkflow::default()
        })),
        422
    );
}

#[test]
fn a_stage_without_room_waits_for_it() {
    let base = start(Limits {
        cluster_tasks: 2,
        ..Limits::default()
    });
    let owner = admin(&base);

    agent(&base, &owner);
    submit(&owner, "other", b"module");

    let workflow = send(
        &owner,
        vec![NewStage {
            shards: 2,
            ..stage("build", &[])
        }],
    );
    let info = owner.workflow(&workflow).unwrap();

    assert_eq!(
        (states(&info), info.stages[0].reason.as_deref()),
        (vec!["waiting"], Some("this cluster has reached its task limit"))
    );
    assert_eq!(
        status(owner.create_workflow(&NewWorkflow {
            stages: vec![NewStage {
                shards: 3,
                ..stage("build", &[])
            }],
            ..NewWorkflow::default()
        })),
        422
    );
}

#[test]
fn a_workflow_goes_on_after_a_restart() {
    let database = database();

    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);
    let build = NewStage {
        shards: 2,
        retries: Some(1),
        ..stage("build", &[])
    };
    let workflow = send(&owner, vec![build, stage("deploy", &["build"]), stage("lint", &[])]);

    work(&worker, &id, true);
    worker.next(&id).unwrap().unwrap();
    server.kill();

    let server = Server::start(database.clone(), Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());
    let id = enroll(&worker, "node");

    assert_eq!(states(&owner.workflow(&workflow).unwrap()), ["running", "waiting", "running"]);

    let mut ran = [(); 3].map(|()| work(&worker, &id, true));

    assert!(ran.iter().position(|line| line == "echo build") < ran.iter().position(|line| line == "echo deploy"));

    ran.sort();
    assert_eq!(ran, ["echo build", "echo deploy", "echo lint"]);

    let cancelled = send(&owner, vec![stage("slow", &[])]);

    owner.cancel_workflow(&cancelled).unwrap();
    server.stop();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();

    assert_eq!(owner.workflow(&workflow).unwrap().status, "done");
    assert_eq!(owner.workflow(&cancelled).unwrap().status, "cancelled");
    assert_eq!(owner.workflow(&workflow).unwrap().stages[0].shards_done, 2);
    server.stop();
}

#[test]
fn a_finished_workflow_leaves_after_the_retention_time() {
    let base = start(Limits {
        retention: Duration::from_secs(1),
        ..Limits::default()
    });
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let workflow = send(&owner, vec![stage("build", &[])]);
    let deadline = Instant::now() + Duration::from_secs(10);

    work(&worker, &id, true);

    while owner.workflow(&workflow).is_ok() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(200));
    }

    assert!(owner.workflows().unwrap().is_empty());
}

fn translation(text: &str) -> NewTranslation {
    NewTranslation {
        text: text.into(),
        ..NewTranslation::default()
    }
}

#[test]
fn the_server_translates_a_pipeline_that_then_runs() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let github = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hello\n";
    let found = owner.translate_workflow(&translation(github)).unwrap();

    assert_eq!((found.format, found.stages.len(), found.problem), (Format::Github, 1, None));

    let workflow = send(&owner, found.stages);

    assert!(work(&worker, &id, true).contains("echo hello"));
    assert_eq!(owner.workflow(&workflow).unwrap().status, "done");
}

#[test]
fn a_file_with_a_mistake_is_an_answer_and_not_a_failure() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let deep = "[".repeat(200_000);

    let unknown = owner.translate_workflow(&translation("jobs:\n  a:\n    needs: b\n    steps: [{run: ls}]\n")).unwrap();

    assert_eq!(unknown.format, Format::Synapse);
    assert_eq!(unknown.problem.unwrap().line, Some(3));

    for text in [deep.clone(), format!("on: {deep}"), format!("pipeline {{ x = {} }}", "(".repeat(200_000))] {
        assert!(owner.translate_workflow(&translation(&text)).unwrap().problem.is_some());
    }

    assert_eq!(status(Client::new(&base, "bad").unwrap().translate_workflow(&translation(""))), 401);
}
