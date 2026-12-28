mod common;

use std::thread;
use std::time::Duration;

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, database, finish, joined, machine, reason, sized, start, status, submit, Server};
use synapse_protocol::application::{NewApplication, Rules};
use synapse_protocol::workflow::{NewStage, NewWorkflow};
use synapse_protocol::{Client, NewTask, RegisterRequest};
use synapse_server::Limits;

fn application(owner: &Client, base: &str, name: &str, rules: Rules) -> Client {
    let created = owner
        .create_application(&NewApplication {
            name: name.into(),
            rules,
        })
        .unwrap();

    assert_eq!(created.application.name, name);

    Client::new(base, &created.key).unwrap()
}

fn queue(client: &Client, job: &str) -> u64 {
    send(client, &sized(client, job, 1))
}

fn stage(command: &str, image: Option<&str>) -> NewWorkflow {
    NewWorkflow {
        stages: vec![NewStage {
            name: "one".into(),
            command: command.into(),
            image: image.map(str::to_string),
            shards: 1,
            timeout_secs: 60,
            ..NewStage::default()
        }],
        ..NewWorkflow::default()
    }
}

#[test]
fn an_application_sends_a_module_once() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let ci = application(&owner, &base, "ci", Rules::default());

    let sha = ci.keep_module(b"module").unwrap();

    assert_eq!(ci.keep_module(b"module").unwrap(), sha);
    assert_eq!(status(ci.get_module(&sha)), 403);
}

#[test]
fn an_application_reads_only_its_own_work() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let ci = application(&owner, &base, "ci", Rules::default());
    let bot = application(&owner, &base, "bot", Rules::default());

    let (private, _) = submit(&owner, "private", b"secret");
    let task = queue(&ci, "mine");

    for stranger in [&ci, &bot] {
        assert_eq!(status(stranger.job("private")), 404);
        assert_eq!(status(stranger.get_input(private, "in.txt")), 404);
        assert_eq!(status(stranger.get_log(private)), 404);
        assert_eq!(status(stranger.cancel_job("private")), 404);
        assert_eq!(status(stranger.release(private)), 404);
    }

    assert_eq!(status(bot.job("mine")), 404);
    assert_eq!(status(bot.create_task(&sized(&bot, "mine", 1))), 409);
    assert_eq!(status(owner.create_task(&sized(&owner, "mine", 1))), 409);
    assert_eq!(status(ci.create_task(&sized(&ci, "private", 1))), 409);
    assert_eq!(status(ci.create_task(&sized(&ci, "wf-1-build", 1))), 400);
    assert_eq!(status(ci.create_task(&sized(&ci, "a/b", 1))), 400);

    for _ in 0..2 {
        let assignment = worker.next(&id).unwrap().unwrap();

        finish(&worker, &id, &assignment).unwrap();
    }

    assert_eq!(ci.job("mine").unwrap().done, 1);
    assert_eq!(owner.job("mine").unwrap().done, 1);
    assert_eq!(status(bot.get_output(task, "out")), 404);
}

#[test]
fn an_application_does_not_administer_the_cluster() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, _) = agent(&base, &owner);
    let ci = application(&owner, &base, "ci", Rules::default());
    let node = owner.nodes().unwrap()[0].key.clone();
    let cluster = ci.cluster().unwrap();

    assert_eq!((cluster.join_token.as_str(), cluster.email), ("", None));
    assert_eq!(
        cluster.application.map(|application| (application.name, application.rules)),
        Some(("ci".into(), Rules::default()))
    );
    assert!(owner.cluster().unwrap().application.is_none());
    assert_eq!(ci.nodes().unwrap().len(), 1);
    assert_eq!(status(ci.revoke(&node)), 403);
    assert_eq!(status(ci.drain(&node)), 403);
    assert_eq!(status(ci.applications()), 403);
    assert_eq!(status(ci.set_rules("ci", &Rules::default())), 403);
    assert_eq!(status(ci.revoke_application("ci")), 403);
    assert_eq!(status(ci.register(&machine("intruder"))), 403);
    assert_eq!(status(worker.applications()), 403);
}

#[test]
fn a_revoked_key_ends_with_its_work() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);
    let ci = application(&owner, &base, "ci", Rules::default());
    let other = application(&owner, &base, "other", Rules::default());

    queue(&ci, "mine");
    queue(&other, "theirs");

    let workflow = ci.create_workflow(&stage("true", None)).unwrap().id;

    owner.revoke_application("ci").unwrap();

    assert_eq!(status(ci.job("mine")), 401);
    assert_eq!(status(owner.revoke_application("ci")), 404);
    assert_eq!(owner.job("mine").unwrap().tasks[0].outcome.as_deref(), Some("cancelled"));
    assert_eq!(owner.workflow(&workflow).unwrap().application.as_deref(), Some("ci"));
    assert_eq!(status(owner.cancel_workflow(&workflow)), 409);

    let assignment = worker.next(&id).unwrap().unwrap();

    finish(&worker, &id, &assignment).unwrap();

    assert_eq!(other.job("theirs").unwrap().done, 1);
    assert!(worker.next(&id).unwrap().is_none());
}

#[test]
fn an_application_runs_only_containers_when_the_owner_says_so() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let ci = application(&owner, &base, "ci", Rules::default());

    ci.create_task(&shell("plain", "true")).unwrap();
    ci.create_workflow(&stage("true", None)).unwrap();

    let contained = Rules {
        containers_only: true,
        ..Rules::default()
    };

    owner.set_rules("ci", &contained).unwrap();

    let inside = NewTask {
        image: Some("alpine:3".into()),
        ..shell("inside", "true")
    };

    let refused = ci.create_task(&shell("outside", "true"));

    assert_eq!(status(refused), 403);
    assert!(reason(ci.create_task(&shell("outside", "true"))).contains("only in a container"));
    assert!(reason(ci.create_workflow(&stage("true", None))).contains("stage one: the application ci"));

    ci.create_task(&inside).unwrap();
    ci.create_workflow(&stage("true", Some("alpine:3"))).unwrap();

    owner.set_rules("ci", &Rules::default()).unwrap();
    ci.create_task(&shell("outside", "true")).unwrap();
}

#[test]
fn a_task_asks_for_no_more_than_the_rules_give() {
    let base = start(Limits::default());
    let owner = admin(&base);

    let rules = Rules {
        max_secs: Some(120),
        max_cpu_millis: Some(500),
        max_memory_mb: Some(64),
        ..Rules::default()
    };

    let ci = application(&owner, &base, "ci", rules);
    let mut slow = shell("job", "true");
    let mut wide = shell("job", "true");
    let mut heavy = shell("job", "true");

    slow.limits.timeout_secs = 121;
    wide.cpu_millis = 600;
    heavy.limits.memory_mb = 65;

    for (task, word) in [(slow, "120 seconds"), (wide, "0.5 CPUs"), (heavy, "64 MB")] {
        assert_eq!(status(ci.create_task(&task)), 422);
        assert!(reason(ci.create_task(&task)).contains(word));
    }

    send(&ci, &shell("job", "true"));

    let (worker, id) = agent(&base, &owner);
    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!((assignment.max_cpu_millis, assignment.limits.memory_mb), (Some(500), 64));

    send(&owner, &shell("free", "true"));

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!((assignment.max_cpu_millis, assignment.limits.memory_mb), (None, 0));
}

#[test]
fn a_new_cpu_limit_reaches_the_queued_tasks() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let ci = application(&owner, &base, "ci", Rules::default());

    send(&ci, &shell("job", "true"));

    let limited = Rules {
        max_cpu_millis: Some(500),
        ..Rules::default()
    };

    owner.set_rules("ci", &limited).unwrap();

    let (worker, id) = agent(&base, &owner);

    assert_eq!(worker.next(&id).unwrap().unwrap().max_cpu_millis, Some(500));
}

#[test]
fn an_application_at_its_limit_leaves_the_node_to_others() {
    let base = start(Limits::default());
    let owner = admin(&base);

    let (worker, id) = joined(
        &base,
        &owner,
        &RegisterRequest {
            cpus: 4,
            ..machine("node")
        },
    );

    let rules = Rules {
        max_tasks: Some(1),
        ..Rules::default()
    };

    let ci = application(&owner, &base, "ci", rules);

    queue(&ci, "first");
    queue(&ci, "second");
    queue(&owner, "owner");

    let first = worker.next(&id).unwrap().unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, owner.job("owner").unwrap().tasks[0].task_id);
    assert!(worker.next(&id).unwrap().is_none());

    let waiting = ci.job("second").unwrap();
    let detail = ci.task(waiting.tasks[0].task_id).unwrap();

    assert!(detail.held.unwrap().contains("at most 1 tasks"));
    assert_eq!(owner.applications().unwrap()[0].running, 1);

    finish(&worker, &id, &first).unwrap();

    assert_eq!(worker.next(&id).unwrap().unwrap().task_id, waiting.tasks[0].task_id);
}

#[test]
fn the_cpu_time_of_a_day_runs_out_and_outlives_a_restart() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let (worker, id) = agent(&server.base, &owner);

    let rules = Rules {
        daily_cpu_secs: Some(1),
        ..Rules::default()
    };

    let ci = application(&owner, &server.base, "ci", rules);

    queue(&ci, "first");
    queue(&ci, "second");

    let first = worker.next(&id).unwrap().unwrap();

    thread::sleep(Duration::from_millis(1200));
    finish(&worker, &id, &first).unwrap();

    assert!(worker.next(&id).unwrap().is_none());
    assert_eq!(status(ci.create_task(&sized(&ci, "third", 1))), 429);
    assert_eq!(status(ci.create_workflow(&stage("true", None))), 429);

    let (owner_token, key) = (owner.token().to_string(), ci.token().to_string());

    server.stop();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, &owner_token).unwrap();
    let ci = Client::new(&server.base, &key).unwrap();
    let known = &owner.applications().unwrap()[0];

    assert_eq!((known.name.as_str(), known.cpu_secs_today, known.rules.daily_cpu_secs), ("ci", 1, Some(1)));
    assert_eq!(status(ci.create_task(&sized(&ci, "third", 1))), 429);
    assert_eq!(ci.job("first").unwrap().done, 1);

    owner.set_rules("ci", &Rules::default()).unwrap();
    ci.create_task(&sized(&ci, "third", 1)).unwrap();
    owner.revoke_application("ci").unwrap();
    server.stop();
}

#[test]
fn a_request_key_belongs_to_who_sent_it() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let ci = application(&owner, &base, "ci", Rules::default());

    let keyed = |job: &str| NewTask {
        request_key: Some("key".into()),
        ..shell(job, "true")
    };

    assert!(!owner.create_task(&keyed("owner")).unwrap().repeated);
    assert!(!ci.create_task(&keyed("ci")).unwrap().repeated);
    assert!(ci.create_task(&keyed("ci")).unwrap().repeated);
}

#[test]
fn names_and_limits_are_checked() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let other = admin(&base);

    let named = |name: &str| NewApplication {
        name: name.into(),
        rules: Rules::default(),
    };

    let zero = Rules {
        max_tasks: Some(0),
        ..Rules::default()
    };

    owner.create_application(&named("ci")).unwrap();
    other.create_application(&named("ci")).unwrap();

    assert_eq!(status(owner.create_application(&named("ci"))), 409);
    assert_eq!(status(owner.create_application(&named("CI"))), 409);
    assert_eq!(status(owner.create_application(&named("a b"))), 400);
    assert_eq!(status(owner.set_rules("ci", &zero)), 422);
    assert_eq!(status(owner.set_rules("nobody", &Rules::default())), 404);
}

#[test]
fn a_command_runs_with_the_key_and_a_private_cache() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let ci = application(&owner, &base, "ci", Rules::default());
    let _machine = Machine::start(&base, &owner);

    let cached = |job: &str, line: &str| NewTask {
        cache: Some("deps".into()),
        ..shell(job, line)
    };

    send(&owner, &cached("poison", "echo owner > \"$SYNAPSE_CACHE/who\""));
    assert_eq!(wait(&owner, "poison", ended).done, 1);

    send(&ci, &cached("clean", "test ! -e \"$SYNAPSE_CACHE/who\""));
    assert_eq!(wait(&ci, "clean", ended).done, 1);
}

#[test]
fn a_machine_may_run_commands_only_in_containers() {
    let base = start(Limits::default());
    let owner = admin(&base);

    let guarded = RegisterRequest {
        containers_only: true,
        labels: vec!["docker".into()],
        ..machine("guarded")
    };

    let (worker, id) = joined(&base, &owner, &guarded);

    assert!(owner.nodes().unwrap()[0].containers_only);
    assert!(reason(owner.create_task(&shell("outside", "true"))).contains("name an image"));

    send(
        &owner,
        &NewTask {
            image: Some("alpine:3".into()),
            ..shell("inside", "true")
        },
    );

    assert_eq!(worker.next(&id).unwrap().unwrap().image.as_deref(), Some("alpine:3"));
}
