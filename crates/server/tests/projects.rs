mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::machine::{ended, send, shell, wait, Machine};
use common::{admin, agent, database, spec, start, status, Server};
use synapse_protocol::project::{Project, ProjectFile, FILES_FEATURE, PATCH_NAME};
use synapse_protocol::workflow::{NewStage, NewWorkflow};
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

    assert!(refused.contains("update the agent"), "{refused}");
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
    let id = worker
        .register(&synapse_protocol::RegisterRequest {
            features: vec![FILES_FEATURE.into()],
            ..common::machine("new")
        })
        .unwrap()
        .agent_id;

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
