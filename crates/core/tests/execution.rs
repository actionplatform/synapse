#[path = "support/shell.rs"]
mod shell;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use shell::*;
use synapse_core::translation::plan::When;

fn steps(body: &str, job: &str) -> String {
    format!("on: push\njobs:\n  main:\n    runs-on: ubuntu-latest\n{job}    steps:\n{body}")
}

fn decode(text: &str) -> String {
    let (mut bytes, mut bits, mut size) = (Vec::new(), 0u32, 0);

    for letter in text.bytes().filter(|letter| *letter != b'=') {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };

        bits = (bits << 6) | u32::from(value);
        size += 6;

        if size >= 8 {
            size -= 8;
            bytes.push((bits >> size) as u8);
        }
    }

    String::from_utf8(bytes).expect("UTF-8")
}

fn report(log: &str, group: &str) -> (Vec<(String, String)>, bool) {
    let outputs = regex::Regex::new(r"(?m)^::synapse-output::(\w+)::([A-Za-z0-9+/=]*)$")
        .expect("a pattern")
        .captures_iter(log)
        .map(|found| (format!("SYNAPSE_OUTPUT_{group}_{}", &found[1]), decode(&found[2]).replace('\\', "\x01")))
        .collect();

    (outputs, found(log, "(?m)^::synapse-skipped::$"))
}

#[test]
fn runs_steps_with_the_environment_files_of_github() {
    let text = steps(
        r#"      - id: one
        run: |
          echo "NAME=it's \"quoted\" \$HOME" >> "$GITHUB_ENV"
          printf 'LONG<<EOF\nfirst\nsecond=2\nEOF\n' >> "$GITHUB_ENV"
          echo "result=done é ✅" >> "$GITHUB_OUTPUT"
          mkdir tools && printf '#!/bin/sh\necho from the path\n' > tools/mine && chmod +x tools/mine
          echo "$PWD/tools" >> "$GITHUB_PATH"
      - run: |
          echo "[$NAME] [${{ env.NAME }}]"
          echo "$LONG"
          mine
      - run: echo '${{ steps.one.outputs.result }} ${{ steps.one.outcome }}' "$LOCAL"
        env:
          LOCAL: local ${{ env.ROOT }}
        working-directory: tools
      - run: echo "gone [${LOCAL-}] $(basename "$PWD")"
      - run: echo summary >> $GITHUB_STEP_SUMMARY
"#,
        "    env:\n      ROOT: root\n",
    );

    let Run { status, log } = run_with(&text, &options("owner/project", &read_fixture));

    assert_eq!(status, Some(0), "{log}");
    expect(
        &log,
        &[
            r#"\[it's "quoted" \$HOME\] \[it's quoted "#,
            r"(?m)^first\nsecond=2\nfrom the path$",
            r"(?m)^done é ✅ success local root$",
            r"(?m)^gone \[\] project$",
            r"==> Summary\nsummary",
        ],
    );
}

#[test]
fn stops_at_a_failure_and_still_runs_the_steps_that_ask_for_it() {
    let Run { status, log } = run(&steps(
        r#"      - id: soft
        run: exit 3
        continue-on-error: true
      - run: echo "soft ${{ steps.soft.outcome }} ${{ steps.soft.conclusion }}"
      - run: |
          false
          echo never
      - run: echo skipped-step
      - run: echo on-failure
        if: failure() && steps.soft.outcome == 'Failure'
      - run: echo always-runs ${{ job.status }}
        if: always()
      - run: echo on-success
        if: success()
"#,
        "",
    ));

    assert_eq!(status, Some(1), "{log}");
    expect(&log, &["(?m)^soft failure success$", "(?m)^on-failure$", "(?m)^always-runs failure$"]);
    assert!(!found(&log, "(?m)^(never|skipped-step|on-success)$"), "{log}");
}

#[test]
fn uses_the_shell_that_a_step_asks_for() {
    let pipe = steps("      - run: false | true\n        shell: SHELL\n", "");

    assert_eq!(run(&pipe.replace("SHELL", "bash")).status, Some(1));
    assert_eq!(run(&pipe.replace("SHELL", "sh")).status, Some(0));
}

#[test]
fn passes_outputs_and_results_between_jobs() {
    let translation = plan(
        r#"on: push
jobs:
  first:
    runs-on: ubuntu-latest
    outputs:
      Version: ${{ steps.v.outputs.version }}
    steps:
      - id: v
        run: printf '%s\n' 'version=1.0\n ✅' >> $GITHUB_OUTPUT
  second:
    needs: first
    if: needs.first.outputs.Version != ''
    runs-on: ubuntu-latest
    steps:
      - run: printf '%s\n' 'got ${{ needs.first.outputs.Version }} ${{ needs.first.result }}'
"#,
    );

    let first = stage(&translation, "first");
    let second = stage(&translation, "second");
    let (mut outputs, _) = report(&execute(first).log, first.groups.last().expect("a group"));

    assert_eq!(outputs, [("SYNAPSE_OUTPUT_FIRST_VERSION".to_string(), "1.0\x01n ✅".to_string())]);

    outputs.push(("SYNAPSE_RESULT_FIRST".into(), "success".into()));

    expect(&execute_script(&second.command, &outputs).log, &[r"(?m)^got 1\.0\\n ✅ success$"]);
    assert!(report(&execute(second).log, "SECOND").1);
}

#[test]
fn keeps_every_character_of_a_long_script() {
    let lines: Vec<String> = (0..900).map(|index| format!(r"          printf '%s\n' '{index}\d'")).collect();
    let Run { status, log } = run(&steps(&format!("      - run: |\n{}\n", lines.join("\n")), ""));

    assert_eq!(status, Some(0), "{log}");
    expect(&log, &[r"(?m)^0\\d$", r"(?m)^899\\d$"]);
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a directory");

    for entry in fs::read_dir(from).expect("a directory") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());

        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

fn output(program: &str, args: &[&str], directory: &Path) -> String {
    let output = Command::new(program).args(args).current_dir(directory).output().expect(program);

    assert!(output.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&output.stderr));

    String::from_utf8(output.stdout).expect("UTF-8")
}

#[test]
fn runs_the_actions_of_the_repository() {
    if cfg!(windows) && std::env::var_os("SYNAPSE_SH").is_none() {
        return;
    }

    let repository = Directory::new();

    copy(&fixture("repository"), repository.path());

    for args in [&["init", "-q", "-b", "trunk"][..], &["add", "."], &["commit", "-q", "-m", "test: add a repository"]] {
        let settings = ["user.name=test", "user.email=test@example.com", "commit.gpgsign=false", "core.hooksPath=/dev/null"];
        let mut all: Vec<&str> = settings.iter().flat_map(|setting| ["-c", setting]).collect();

        all.extend_from_slice(args);
        output("git", &all, repository.path());
    }

    let read = |_: &str, _: &str, path: &str| Ok(fs::read_to_string(fixture(&format!("repository/{path}"))).ok());
    let workflow = fs::read_to_string(fixture("repository/.github/workflows/ci.yml")).expect("a workflow");
    let translation = translate(&workflow, &options("owner/repository", &read));

    let command = stage(&translation, "main")
        .command
        .replace("https://github.com/owner/repository.git", &repository.path().display().to_string().replace('\\', "/"));

    let node = output("node", &["-p", "process.execPath"], repository.path()).trim().replace('\\', "/");
    let Run { status, log } = execute_script(&command, &[("sy_js_20".into(), node)]);

    assert_eq!(gaps(&translation.plan.notes), Vec::<&str>::new());
    assert_eq!(status, Some(0), "{log}");
    expect(
        &log,
        &[
            "(?m)^hello Ada from the composite action$",
            "(?m)^greeting is HELLO ADA$",
            r"(?m)^branch trunk, commit [0-9a-f]{40}$",
            "(?m)^javascript says hi, loud=true, dashed=1$",
            "(?m)^answer 42 exported yes$",
            r"(?m)==> Post .*\n(.*\n)*cleaned up saved-state$",
        ],
    );
    assert!(log.find("cleaned up") > log.find("answer 42"), "{log}");
}

fn download(repository: &str, reference: &str, path: &str) -> Result<Option<String>, String> {
    let url = format!("https://raw.githubusercontent.com/{repository}/{reference}/{path}");

    for attempt in 1..=5 {
        let output =
            Command::new("curl").args(["-sL", "-w", "\n%{http_code}", &url]).output().map_err(|failure| failure.to_string())?;

        let text = String::from_utf8_lossy(&output.stdout);

        match text.rsplit_once('\n') {
            Some((body, "200")) => return Ok(Some(body.to_string())),
            Some((_, "404")) => return Ok(None),
            _ => sleep(Duration::from_secs(attempt * 2)),
        }
    }

    Ok(None)
}

#[test]
fn sets_up_real_tools() {
    if std::env::var_os("SYNAPSE_NETWORK").is_none() {
        return;
    }

    let text = steps(
        r#"      - uses: actions/checkout@v4
        with: {repository: octocat/Hello-World}
      - run: test -f README
      - uses: actions/setup-python@v5
        with: {python-version: "3.12"}
      - uses: actions/setup-node@v4
        with: {node-version: 22.x}
      - run: |
          python --version
          python3 -c 'import sys; print("python3", sys.version_info[:2])'
          python -m pip install -q six && python -c 'import six; print("six", six.__version__)'
          node -p '"node " + process.versions.node.split(".")[0]'
          npm --version
      - id: hello
        uses: actions/hello-world-javascript-action@main
        with: {who-to-greet: Synapse}
      - run: echo "time ${{ steps.hello.outputs.time }}"
      - uses: snok/install-poetry@v1
        with: {version: 1.8.3, virtualenvs-in-project: true}
      - shell: bash
        run: |
          poetry --version
          poetry init -n --name sample --python ^3.12
          poetry add six
          poetry run python -c 'import six, sys; print("inside", sys.prefix != sys.base_prefix)'
"#,
        "",
    );

    let Run { status, log } = run_with(&text, &options("", &download));

    assert_eq!(status, Some(0), "{log}");
    expect(
        &log,
        &[
            r"(?m)^Python 3\.12\.\d+$",
            r"(?m)^python3 \(3, 12\)$",
            r"(?m)^six \d",
            "(?m)^node 22$",
            "Hello,? Synapse",
            r"(?m)^time .*\d",
            r"Poetry \(version 1\.8\.3\)",
            "(?m)^inside True$",
        ],
    );
}

fn pipeline(body: &str, sections: &str) -> String {
    format!("pipeline {{\n  agent any\n{sections}\n  stages {{\n{body}\n  }}\n}}\n")
}

#[test]
fn runs_stages_in_one_directory_with_their_variables() {
    let Run { status, log } = run(&pipeline(
        r#"    stage('Build') {
      environment { LOCAL = "${NAME}-local" }
      steps {
        sh 'echo "$NAME $LOCAL $STAGE_NAME" > made.txt'
        sh """
          cat made.txt
          echo "groovy ${env.NAME} \$NAME ${params.TARGET}"
        """
        dir('sub/dir') { sh 'basename "$PWD"' }
        withEnv(['EXTRA=more']) { sh 'echo "extra $EXTRA"' }
      }
    }
    stage('Later') {
      when { expression { params.TARGET == 'prod' } }
      steps { echo "later ${params.TARGET}"; sh 'test -f made.txt && echo "kept [${LOCAL-}]"' }
    }
    stage('Never') {
      when { not { environment name: 'NAME', value: 'app' } }
      steps { echo 'never' }
    }"#,
        r"  environment { NAME = 'app' }
  parameters { choice(name: 'TARGET', choices: ['prod', 'test'], description: 'Where') }",
    ));

    assert_eq!(status, Some(0), "{log}");
    expect(
        &log,
        &[
            "(?m)^app app-local Build$",
            "(?m)^groovy app app prod$",
            "(?m)^dir$",
            "(?m)^extra more$",
            "(?m)^later prod$",
            r"(?m)^kept \[\]$",
        ],
    );
    assert!(!found(&log, "(?m)^never$"), "{log}");
}

#[test]
fn runs_the_post_steps_that_match_the_result() {
    let Run { status, log } = run(&pipeline(
        r"    stage('Fails') {
      steps { sh 'exit 4' }
      post { failure { echo 'stage failed' } success { echo 'stage passed' } }
    }
    stage('After') { steps { echo 'after' } }",
        "  post { always { echo 'always' } failure { echo 'pipeline failed' } success { echo 'pipeline passed' } }",
    ));

    assert_eq!(status, Some(4), "{log}");
    expect(&log, &["(?m)^stage failed$", "(?m)^always$", "(?m)^pipeline failed$"]);
    assert!(!found(&log, "(?m)^(after|stage passed|pipeline passed)$"), "{log}");
}

#[test]
fn runs_parallel_stages_of_one_directory_together() {
    let parallel = |second: &str| {
        let body = r#"    stage('Prepare') { steps { sh 'echo ready > file' } }
    stage('Tests') {
      parallel {
        stage('One') { steps { sh 'echo "one $(cat file)"' } }
        stage('Two') { steps { sh 'SECOND' } }
      }
    }
    stage('End') { steps { echo 'end' } }"#;

        run(&pipeline(&body.replace("SECOND", second), ""))
    };

    let good = parallel(r#"echo "two $(cat file)""#);

    assert_eq!(good.status, Some(0), "{}", good.log);
    expect(&good.log, &["(?m)^one ready$", "(?m)^two ready$", "(?m)^end$"]);

    let bad = parallel("exit 5");

    assert_eq!(bad.status, Some(5), "{}", bad.log);
    assert!(!found(&bad.log, "(?m)^end$"), "{}", bad.log);
}

#[test]
fn retries_and_catches_errors() {
    let Run { status, log } = run(&pipeline(
        r#"    stage('A') {
      steps {
        retry(3) { sh 'echo x >> tries; test "$(wc -l < tries)" -eq 3' }
        catchError(buildResult: 'SUCCESS') { sh 'false' }
        script {
          def name = 'value'
          if (env.CI == 'true') { echo "yes ${name}" } else { echo 'no' }
        }
      }
    }"#,
        "",
    ));

    assert_eq!(status, Some(0), "{log}");
    expect(&log, &["(?m)^yes value$"]);
    assert!(!found(&log, "(?m)^no$"), "{log}");
}

#[test]
fn starts_later_stages_after_a_failed_job_only_when_post_asks() {
    let translation = plan(
        "pipeline {
  agent none
  stages { stage('Work') { agent any steps { sh 'true' } } }
  post { failure { echo 'broken' } always { echo 'done' } }
}
",
    );

    assert_eq!(stage(&translation, "Pipeline-failure").when, When::Failure);
    assert_eq!(stage(&translation, "Pipeline-always").when, When::Always);
    expect(&execute(stage(&translation, "Pipeline-always")).log, &["(?m)^done$"]);
}

#[test]
fn maps_runners_to_labels() {
    let cases: [(&str, &str, &[&str]); 6] = [
        ("ubuntu-latest", "echo", &[]),
        ("ubuntu-24.04", "sudo apt-get install -y jq", &["linux"]),
        ("ubuntu-latest", "docker build .", &["docker"]),
        ("windows-2022", "echo", &["windows"]),
        ("macos-latest", "echo", &["macos"]),
        ("[self-hosted, linux, x64, gpu]", "echo", &["linux", "gpu"]),
    ];

    for (place, script, labels) in cases {
        let translation = plan(&format!("on: push\njobs:\n  main:\n    runs-on: {place}\n    steps:\n      - run: {script}\n"));

        assert_eq!(stage(&translation, "main").runs_on, labels, "{place} {script}");
    }
}

#[test]
fn refuses_scripted_pipelines() {
    let translation = plan("node('linux') {\n  sh 'make'\n}\n");
    let problem = translation.problem.expect("a problem");

    assert!(problem.message.contains("only declarative pipelines are supported"), "{}", problem.message);
}

#[test]
fn asks_for_the_repository_only_when_the_pipeline_needs_the_code() {
    let github = |step: &str| steps(step, "");
    let cases = [
        (github("      - run: echo ok\n"), false),
        (github("      - uses: actions/checkout@v4\n"), true),
        (github("      - uses: actions/checkout@v4\n        with:\n          repository: a/b\n"), false),
        (github("      - uses: ./.github/actions/setup\n"), true),
        (pipeline("    stage('a') { steps { sh 'make' } }", ""), true),
        ("pipeline {\n  agent none\n  stages { stage('a') { steps { echo 'ok' } } }\n}\n".to_string(), false),
    ];

    for (text, needed) in cases {
        assert_eq!(plan(&text).plan.checkout, needed, "{text}");
    }
}
