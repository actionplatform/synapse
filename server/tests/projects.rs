mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, database, report, spec, start, status, submit, Server};
use synapse_protocol::project::{Project, ProjectFile, FILES_FEATURE, PATCH_NAME};
use synapse_protocol::workflow::{NewStage, NewWorkflow, When, WorkflowInfo};
use synapse_protocol::{Client, NewTask};
use synapse_server::Limits;

fn upload(owner: &Client, files: &[(&str, &str)]) -> (String, Vec<String>) {
    let contents: Vec<&str> = files.iter().map(|(_, content)| *content).collect();
    let shas = owner.put_files(&contents).unwrap();

    let files = files.iter().zip(&shas).map(|((path, content), sha)| ProjectFile {
        path: path.to_string(),
        sha: sha.clone(),
        size: content.len() as u64,
        executable: path.ends_with(".sh"),
    });

    (
        owner
            .put_project(&Project {
                files: files.collect(),
            })
            .unwrap(),
        shas,
    )
}

/// More than the server loads when it starts.
fn large(byte: u8) -> Vec<u8> {
    vec![byte; 100_000]
}

fn enroll_with_files(worker: &Client) -> String {
    let request = synapse_protocol::RegisterRequest {
        features: vec![FILES_FEATURE.into()],
        ..common::machine("new")
    };

    worker.register(&request).unwrap().agent_id
}

fn on_project(job: &str, line: &str, project: &str) -> NewTask {
    NewTask {
        project: Some(project.into()),
        ..shell(job, line)
    }
}

#[test]
fn a_command_runs_in_the_project_and_returns_files_and_a_patch() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _machine = Machine::start(&base, &owner);

    let (project, _) = upload(
        &owner,
        &[
            (".gitignore", "dist/\n"),
            ("src/a.txt", "one\n"),
            ("src/copy.txt", "one\n"),
            ("tools/build.sh", "#!/bin/sh\necho built\n"),
        ],
    );

    let line = "sh tools/build.sh && mkdir -p dist/deep && echo wheel > dist/deep/a.whl && echo two >> src/a.txt && echo r > report.xml && exit 3";

    let task = NewTask {
        artifacts: vec!["dist/**/*.whl".into(), "report.xml".into()],
        patch: true,
        ..on_project("job", line, &project)
    };

    let id = send(&owner, &task);
    let info = wait(&owner, "job", ended);

    assert_eq!(info.tasks[0].outcome.as_deref(), Some("exit code 3"));
    assert_eq!(info.tasks[0].outputs, [PATCH_NAME, "dist/deep/a.whl", "output.log", "report.xml"]);
    assert_eq!(owner.get_output(id, "dist/deep/a.whl").unwrap(), b"wheel\n");
    assert_eq!(owner.get_log(id).unwrap(), b"built\n");

    let patch = String::from_utf8(owner.get_output(id, PATCH_NAME).unwrap()).unwrap();

    assert_eq!(patch, "diff --git a/src/a.txt b/src/a.txt\n--- a/src/a.txt\n+++ b/src/a.txt\n@@ -1 +1,2 @@\n one\n+two\n");

    let id = send(&owner, &on_project("again", "cat src/a.txt src/copy.txt; ls -A | sort | tr '\\n' ' '", &project));

    assert_eq!(wait(&owner, "again", ended).done, 1);
    assert_eq!(owner.get_log(id).unwrap(), b"one\none\n.gitignore src tools ");
}

#[cfg(unix)]
#[test]
fn an_executable_file_stays_executable() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _machine = Machine::start(&base, &owner);
    let (project, _) = upload(&owner, &[("run.sh", "#!/bin/sh\necho ran\n"), ("plain.txt", "")]);
    let id = send(&owner, &on_project("job", "./run.sh && test ! -x plain.txt", &project));

    assert_eq!(wait(&owner, "job", ended).done, 1);
    assert_eq!(owner.get_log(id).unwrap(), b"ran\n");
}

#[test]
fn a_cache_stays_on_the_machine_and_needs_an_agent_that_knows_it() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let cached = |job: &str, line: &str, cache: &str| NewTask {
        cache: Some(cache.into()),
        ..shell(job, line)
    };

    {
        let _machine = Machine::start(&base, &owner);
        let first = send(&owner, &cached("first", "echo kept > \"$SYNAPSE_CACHE/a\" && test -n \"$PIP_CACHE_DIR\"", "deps"));

        assert_eq!(wait(&owner, "first", ended).done, 1, "{:?}", owner.get_log(first));

        let same = send(&owner, &cached("same", "cat \"$SYNAPSE_CACHE/a\"", "deps"));
        let other = send(&owner, &cached("other", "ls -A \"$SYNAPSE_CACHE\"", "more"));

        assert_eq!(wait(&owner, "same", ended).done, 1);
        assert_eq!(wait(&owner, "other", ended).done, 1);
        assert_eq!(owner.get_log(same).unwrap(), b"kept\n");
        assert_eq!(owner.get_log(other).unwrap(), b"");
    }

    assert_eq!(status(owner.create_task(&cached("bad", "true", "../a"))), 422);

    let old = admin(&base);
    let _agent = agent(&base, &old);
    let refused = old.create_task(&cached("job", "true", "deps")).unwrap_err().to_string();

    assert!(refused.contains("too old"), "{refused}");
}

#[test]
fn only_what_is_missing_is_sent() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let stranger = admin(&base);
    let (project, shas) = upload(&owner, &[("a", "one"), ("b", "two")]);
    let new = "0".repeat(64);
    let asked = [shas[0].clone(), new.clone(), shas[1].clone(), project.clone()];

    assert_eq!(owner.missing_files(&asked).unwrap(), [new]);
    assert_eq!(stranger.missing_files(&asked).unwrap(), asked);
}

#[test]
fn a_bad_project_is_refused() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let sha = owner.put_files(&["content"]).unwrap().remove(0);

    let project = |path: &str, sha: &str| Project {
        files: vec![ProjectFile {
            path: path.into(),
            sha: sha.into(),
            size: 7,
            executable: false,
        }],
    };

    assert_eq!(status(owner.put_project(&project("a", &"0".repeat(64)))), 422);
    assert_eq!(status(owner.put_project(&project("../a", &sha))), 422);
    assert_eq!(status(owner.create_task(&on_project("job", "true", &sha))), 422);
    assert_eq!(status(owner.create_task(&on_project("job", "true", &"0".repeat(64)))), 422);

    let hidden = serde_json::to_string(&project("../../a", &sha)).unwrap();
    let hidden = owner.put_files(&[hidden]).unwrap().remove(0);

    assert_eq!(status(owner.create_task(&on_project("job", "true", &hidden))), 422);

    let module = NewTask {
        artifacts: vec!["*".into()],
        ..spec("job", &sha)
    };

    assert_eq!(status(owner.create_task(&module)), 422);
}

#[test]
fn an_agent_reads_only_the_project_of_its_task() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let (project, shas) = upload(&owner, &[("a", "one")]);
    let (other, other_shas) = upload(&owner, &[("a", "two")]);
    let (old, _) = agent(&base, &owner);

    let refused = owner.create_task(&on_project("job", "true", &project)).unwrap_err().to_string();

    assert!(refused.contains("too old"), "{refused}");

    let worker = common::node(&base, &synapse_protocol::cluster::join_token(owner.token()));
    let id = enroll_with_files(&worker);

    send(&owner, &on_project("job", "true", &project));

    assert_eq!(status(worker.read_files(&project, &shas)), 404);

    let assignment = worker.next(&id).unwrap().unwrap();

    assert_eq!(assignment.project.as_deref(), Some(project.as_str()));
    assert_eq!(worker.read_files(&project, &shas).unwrap(), [b"one"]);
    assert!(worker.get_module(&project).is_ok());
    assert_eq!(status(worker.read_files(&project, &other_shas)), 404);
    assert_eq!(status(worker.read_files(&other, &other_shas)), 404);
    assert_eq!(status(worker.get_module(&other)), 404);
    assert_eq!(status(old.read_files(&project, &shas)), 404);
    assert_eq!(status(worker.missing_files(&shas)), 403);
    assert_eq!(status(worker.put_files(&["x"])), 403);

    let attempt = synapse_protocol::Attempt {
        agent_id: id,
        id: assignment.attempt_id,
    };

    assert_eq!(status(worker.put_output(assignment.task_id, Some(&attempt), "../up", b"x".to_vec())), 400);

    worker.put_output(assignment.task_id, Some(&attempt), "dist/a b.txt", b"x".to_vec()).unwrap();

    assert_eq!(owner.get_output(assignment.task_id, "dist/a b.txt").unwrap(), b"x");
}

#[test]
fn a_stage_of_a_workflow_takes_a_project() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _machine = Machine::start(&base, &owner);
    let (project, _) = upload(&owner, &[("a.txt", "one\n")]);

    let stage = NewStage {
        name: "test".into(),
        command: "cp a.txt b.txt".into(),
        shards: 1,
        timeout_secs: 60,
        project: Some(project),
        artifacts: vec!["b.txt".into()],
        env: BTreeMap::new(),
        ..NewStage::default()
    };

    let unknown = NewStage {
        project: Some("0".repeat(64)),
        ..stage.clone()
    };

    assert_eq!(
        status(owner.create_workflow(&NewWorkflow {
            stages: vec![unknown],
            ..NewWorkflow::default()
        })),
        422
    );

    let id = owner
        .create_workflow(&NewWorkflow {
            stages: vec![stage],
            ..NewWorkflow::default()
        })
        .unwrap()
        .id;
    let job = format!("{id}-test");
    let info = wait(&owner, &job, ended);

    assert_eq!(owner.get_output(info.tasks[0].task_id, "b.txt").unwrap(), b"one\n");
}

#[test]
fn a_project_stays_while_a_task_needs_it_and_leaves_after() {
    let storage = database();
    let limits = Limits {
        retention: Duration::from_secs(4),
        ..Limits::default()
    };
    let server = Server::start(storage.clone(), limits.clone());
    let owner = admin(&server.base);
    let (project, shas) = upload(&owner, &[("a", "one"), ("b", "two")]);

    send(&owner, &on_project("job", "true", &project));
    server.stop();

    let server = Server::start(storage, limits);
    let owner = Client::new(&server.base, owner.token()).unwrap();

    assert_eq!(owner.read_files(&project, &shas).unwrap(), [b"one", b"two"]);

    std::thread::sleep(Duration::from_secs(12));

    assert_eq!(owner.missing_files(&shas).unwrap(), shas);

    server.stop();
}

fn step(name: &str, needs: &[&str], command: &str) -> NewStage {
    NewStage {
        name: name.into(),
        needs: needs.iter().map(|need| need.to_string()).collect(),
        command: command.into(),
        shards: 1,
        timeout_secs: 120,
        ..NewStage::default()
    }
}

fn run(owner: &Client, stages: Vec<NewStage>) -> anyhow::Result<String> {
    let workflow = NewWorkflow {
        stages,
        ..NewWorkflow::default()
    };

    Ok(owner.create_workflow(&workflow)?.id)
}

fn settled(owner: &Client, id: &str) -> WorkflowInfo {
    let deadline = Instant::now() + Duration::from_secs(60);

    loop {
        let info = owner.workflow(id).unwrap();

        if info.status != "running" {
            return info;
        }

        assert!(Instant::now() < deadline, "{info:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_stage_finds_the_files_of_every_shard_before_it() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let _machine = Machine::start(&base, &owner);
    let (project, _) = upload(&owner, &[("list.txt", "base\n")]);

    let test = NewStage {
        shards: 2,
        artifacts: vec!["out/*.txt".into()],
        ..step("test", &[], "mkdir out && echo part $SYNAPSE_SHARD > out/a.txt && exit $((SYNAPSE_SHARD - 1))")
    };
    let merge = NewStage {
        when: When::Always,
        project: Some(project),
        files_from: vec!["test".into(), "skipped".into()],
        patch: true,
        ..step(
            "merge",
            &["test", "skipped"],
            "cat list.txt needs/test/1/out/a.txt needs/test/2/out/a.txt && find needs -type f | wc -l | tr -d ' '",
        )
    };
    let skipped = NewStage {
        artifacts: vec!["*".into()],
        ..step("skipped", &["test"], "true")
    };

    let id = run(&owner, vec![test, skipped, merge]).unwrap();
    let info = settled(&owner, &id);
    let merged = owner.job(&format!("{id}-merge")).unwrap();

    assert_eq!(info.stages[2].state, "done", "{info:?}");
    assert_eq!(owner.get_log(merged.tasks[0].task_id).unwrap(), b"base\npart 1\npart 2\n2\n");
    assert_eq!(merged.tasks[0].outputs, ["output.log"]);
}

#[test]
fn the_files_of_a_stage_survive_a_restart() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let worker = common::node(&server.base, &synapse_protocol::cluster::join_token(owner.token()));
    let id = enroll_with_files(&worker);
    let build = NewStage {
        artifacts: vec!["a".into()],
        ..step("build", &[], "true")
    };
    let next = NewStage {
        files_from: vec!["build".into()],
        ..step("next", &["build", "slow"], "true")
    };
    let workflow = run(&owner, vec![build, step("slow", &[], "true"), next]).unwrap();

    let first = worker.next(&id).unwrap().unwrap();

    worker.put_output(first.task_id, None, "a", large(b'l')).unwrap();
    report(&worker, &id, &first, true).unwrap();
    server.kill();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let worker = Client::new(&server.base, worker.token()).unwrap().with_identity(worker.identity().unwrap());
    let id = enroll_with_files(&worker);
    let slow = worker.next(&id).unwrap().unwrap();

    report(&worker, &id, &slow, true).unwrap();

    let next = worker.next(&id).unwrap().unwrap();
    let sha = next.project.unwrap();
    let project: Project = serde_json::from_slice(&worker.get_module(&sha).unwrap()).unwrap();

    assert_eq!(project.files[0].path, "needs/build/1/a");
    assert_eq!(worker.read_files(&sha, &[project.files[0].sha.clone()]).unwrap(), [large(b'l')]);
    assert_eq!(owner.workflow(&workflow).unwrap().stages[2].state, "running");
    server.stop();
}

#[test]
fn large_files_are_read_after_a_restart() {
    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let worker = common::node(&server.base, &synapse_protocol::cluster::join_token(owner.token()));
    let id = enroll_with_files(&worker);

    let (ended, _) = submit(&owner, "ended", b"small");
    let assignment = worker.next(&id).unwrap().unwrap();

    worker.put_output(ended, None, "out", large(b'o')).unwrap();
    worker.put_output(ended, None, "output.log", large(b'g')).unwrap();
    report(&worker, &id, &assignment, true).unwrap();

    let (waiting, module) = submit(&owner, "waiting", &large(b'i'));
    let text = String::from_utf8(large(b'p')).unwrap();
    let (project, shas) = upload(&owner, &[("large.txt", &text), ("small.txt", "small")]);

    send(&owner, &on_project("project", "true", &project));
    server.kill();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();

    for _ in 0..2 {
        assert_eq!(owner.get_output(ended, "out").unwrap(), large(b'o'));
        assert_eq!(owner.get_log(ended).unwrap(), large(b'g'));
        assert_eq!(owner.get_input(waiting, "in.txt").unwrap(), large(b'i'));
        assert_eq!(owner.get_module(&module).unwrap(), large(b'i'));
        assert_eq!(owner.read_files(&project, &shas).unwrap(), [large(b'p'), b"small".to_vec()]);
    }

    owner.cancel_job("waiting").unwrap();

    assert_eq!(status(owner.get_input(waiting, "in.txt")), 404);
    server.stop();
}

fn left(owner: &Client, job: &str) -> Vec<String> {
    owner.job(job).unwrap().tasks[0].outputs.clone()
}

#[test]
fn the_files_of_a_workflow_that_ended_can_be_deleted() {
    const SIZE: usize = 1 << 20;

    let database = database();
    let server = Server::start(database.clone(), Limits::default());
    let owner = admin(&server.base);
    let worker = common::node(&server.base, &synapse_protocol::cluster::join_token(owner.token()));
    let id = enroll_with_files(&worker);
    let used = |owner: &Client| owner.cluster().unwrap().storage_bytes;

    let build = NewStage {
        artifacts: vec!["a".into()],
        ..step("build", &[], "true")
    };
    let next = NewStage {
        files_from: vec!["build".into()],
        ..step("next", &["build", "slow"], "true")
    };
    let workflow = run(&owner, vec![build, step("slow", &["build"], "true"), next]).unwrap();
    let job = format!("{workflow}-build");

    let first = worker.next(&id).unwrap().unwrap();

    assert_eq!(status(owner.free_job(&job)), 409);

    worker.put_output(first.task_id, None, "a", vec![1; SIZE]).unwrap();
    worker.put_output(first.task_id, None, "output.log", b"built".to_vec()).unwrap();
    report(&worker, &id, &first, true).unwrap();

    assert_eq!(status(owner.free_job(&job)), 409);
    assert_eq!(status(owner.free_workflow(&workflow)), 409);

    let slow = worker.next(&id).unwrap().unwrap();

    report(&worker, &id, &slow, true).unwrap();

    let next = worker.next(&id).unwrap().unwrap();

    assert!(used(&owner) > 2 * SIZE as u64);

    report(&worker, &id, &next, true).unwrap();

    assert!((SIZE as u64..2 * SIZE as u64).contains(&used(&owner)));
    assert_eq!(status(admin(&server.base).free_job(&job)), 404);
    assert!(owner.free_workflow(&workflow).unwrap().freed_bytes >= SIZE as u64);
    assert_eq!(owner.free_job(&job).unwrap().freed_bytes, 0);
    assert!(used(&owner) < SIZE as u64);

    server.kill();

    let server = Server::start(database, Limits::default());
    let owner = Client::new(&server.base, owner.token()).unwrap();

    assert_eq!(left(&owner, &job), ["output.log"]);
    assert_eq!(owner.get_log(first.task_id).unwrap(), b"built");
    assert!(used(&owner) < SIZE as u64);
    server.stop();
}

#[test]
fn an_answer_tells_when_the_storage_is_almost_full() {
    let limits = Limits {
        cluster_bytes: 1 << 20,
        ..Limits::default()
    };
    let base = start(limits);
    let owner = admin(&base);
    let waiting = |job: &str| NewTask {
        wait_for_node: true,
        ..shell(job, "true")
    };

    assert_eq!(owner.create_task(&waiting("one")).unwrap().storage_left_bytes, None);

    owner.put_module(vec![1; 960 << 10]).unwrap();

    assert!(owner.create_task(&waiting("two")).unwrap().storage_left_bytes.is_some_and(|left| left < 100 << 10));
}

#[test]
fn files_come_only_from_a_stage_that_leaves_them() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let taking = |needs: &[&str]| NewStage {
        files_from: vec!["build".into()],
        ..step("next", needs, "true")
    };
    let build = NewStage {
        artifacts: vec!["a".into()],
        ..step("build", &[], "true")
    };

    assert_eq!(status(run(&owner, vec![build.clone(), taking(&[])])), 422);
    assert_eq!(status(run(&owner, vec![step("build", &[], "true"), taking(&["build"])])), 422);
    assert!(run(&owner, vec![build, taking(&["build"])]).is_ok());
}
