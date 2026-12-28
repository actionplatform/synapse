use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use synapse_protocol::cluster;

use crate::data_dir;
use crate::gateway::{Asset, Gateway, KEY_HEADER};
use crate::network::{lan_addresses, Interface};
use crate::session::Session;

const KEY: &str = "window-key";
const PASSWORD: &str = "correct horse battery";
const PATIENCE: Duration = Duration::from_secs(60);

fn new_server() -> Value {
    json!({ "shared": false, "owner": { "email": "Ana@Example.com", "password": PASSWORD } })
}

struct Desk {
    base: String,
    session: Arc<Mutex<Session>>,
    client: reqwest::Client,
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("synapse-desktop-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    dir
}

async fn open(dir: &Path) -> Desk {
    let folder = dir.to_path_buf();
    let session = tokio::task::spawn_blocking(move || Session::open(folder, 0)).await.unwrap();
    let session = Arc::new(Mutex::new(session));
    let assets = |path: &str| {
        matches!(path, "/dashboard/nodes" | "/_next/static/app.js").then(|| Asset {
            bytes: b"<html>".to_vec(),
            mime: "text/html".into(),
        })
    };
    let router = Gateway::new(session.clone(), KEY.into(), Box::new(assets)).unwrap().router();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());

    tokio::spawn(async move { axum::serve(listener, router).await });

    Desk {
        base,
        session,
        client: reqwest::Client::new(),
    }
}

impl Desk {
    async fn control(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let answer = self
            .client
            .request(method, format!("{}/desktop/{path}", self.base))
            .header(KEY_HEADER, KEY)
            .json(&body)
            .send()
            .await
            .unwrap();

        (answer.status(), answer.json().await.unwrap())
    }

    async fn state(&self) -> Value {
        self.control(Method::GET, "state", json!({})).await.1
    }

    async fn joined(&self) {
        self.until(|state| state["agent"]["joined"] == json!(true)).await;
    }

    async fn until(&self, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;

        loop {
            let state = self.state().await;

            if ready(&state) {
                return state;
            }

            assert!(Instant::now() < deadline, "the agent did not get there: {state}");

            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn nodes(&self, token: &str) -> reqwest::Response {
        self.client.get(format!("{}/v1/nodes", self.base)).bearer_auth(token).send().await.unwrap()
    }

    async fn close(&self) {
        let session = self.session.clone();

        tokio::task::spawn_blocking(move || session.lock().unwrap().close()).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_a_server_and_brings_it_back() {
    let dir = folder("server");
    let desk = open(&dir).await;

    assert_eq!(desk.state().await["mode"], Value::Null);
    assert_eq!(desk.nodes("none").await.status(), StatusCode::SERVICE_UNAVAILABLE);

    let (status, state) = desk.control(Method::POST, "server", new_server()).await;
    let token = state["token"].as_str().unwrap().to_string();

    assert_eq!((status, &state["mode"]), (StatusCode::OK, &json!("server")));
    assert_eq!(state["addresses"], json!([]));
    assert_eq!(state["cluster"]["email"], json!("ana@example.com"));
    assert_eq!(desk.nodes(&token).await.json::<Value>().await.unwrap(), json!([]));
    assert_eq!(desk.nodes("weak").await.status(), StatusCode::UNAUTHORIZED);

    let uploaded = desk
        .client
        .put(format!("{}/v1/modules", desk.base))
        .bearer_auth(&token)
        .body(vec![7u8; 3 * 1024 * 1024])
        .send()
        .await
        .unwrap();

    assert!(uploaded.status().is_success());

    let task = json!({
        "job_id": "kept",
        "module_sha": "",
        "args": [],
        "input_names": [],
        "limits": { "memory_mb": 1, "fuel": 1, "timeout_secs": 1 },
        "command": "true"
    });
    let sent = desk.client.post(format!("{}/v1/tasks", desk.base)).bearer_auth(&token).json(&task).send().await.unwrap();

    assert!(sent.status().is_success());

    desk.close().await;

    assert!(dir.join("synapse.db").is_file());

    let again = open(&dir).await;
    let state = again.state().await;

    assert_eq!((&state["mode"], &state["token"]), (&json!("server"), &json!(token)));

    let job = again.client.get(format!("{}/v1/jobs/kept", again.base)).bearer_auth(&token).send().await.unwrap();

    assert_eq!(job.json::<Value>().await.unwrap()["total"], json!(1));

    let (_, left) = again.control(Method::POST, "leave", json!({})).await;

    assert_eq!(left["mode"], Value::Null);

    let (_, back) = again.control(Method::POST, "server", json!({ "shared": false })).await;

    assert_eq!(back["token"], json!(token));

    again.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn joins_a_cluster_with_either_token() {
    let (host_dir, dir) = (folder("host"), folder("agent"));
    let host = open(&host_dir).await;
    let (_, hosted) = host.control(Method::POST, "server", new_server()).await;
    let admin = hosted["token"].as_str().unwrap().to_string();
    let upstream = host.session.lock().unwrap().upstream().unwrap();
    let desk = open(&dir).await;

    for (token, screens) in [(cluster::join_token(&admin), Value::Null), (admin.clone(), json!(admin))] {
        let body = json!({ "address": upstream, "token": token });
        let (status, state) = desk.control(Method::POST, "join", body).await;

        assert_eq!((status, &state["token"]), (StatusCode::OK, &screens));

        desk.joined().await;
    }

    let nodes: Value = desk.nodes(&admin).await.json().await.unwrap();
    let nodes = nodes.as_array().unwrap();

    assert!(!nodes.is_empty());

    for node in nodes {
        assert_eq!(node["key"], nodes[0]["key"]);
        assert!(node["labels"].as_array().unwrap().contains(&json!("desktop")));
        assert_eq!(node["shell"], json!(true));
    }

    desk.control(Method::POST, "leave", json!({})).await;

    assert!(!std::fs::read_to_string(dir.join("settings.json")).unwrap().contains(&admin));

    desk.close().await;
    host.close().await;
    let _ = std::fs::remove_dir_all(host_dir);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn remembers_that_remote_installation_was_turned_off() {
    let dir = folder("remote-install");
    let desk = open(&dir).await;

    assert_eq!(desk.state().await["remote_install"], json!(true));

    let (status, state) = desk.control(Method::POST, "remote-install", json!({ "allowed": false })).await;

    assert_eq!((status, &state["remote_install"]), (StatusCode::OK, &json!(false)));

    let again = open(&dir).await;

    assert_eq!(again.state().await["remote_install"], json!(false));

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_machine_stops_and_joins_again_with_a_new_key() {
    let (host_dir, dir) = (folder("revoke-host"), folder("revoke-agent"));
    let host = open(&host_dir).await;
    let (_, hosted) = host.control(Method::POST, "server", new_server()).await;
    let admin = hosted["token"].as_str().unwrap().to_string();
    let upstream = host.session.lock().unwrap().upstream().unwrap();
    let desk = open(&dir).await;
    let join = json!({ "address": upstream, "token": admin });

    desk.control(Method::POST, "join", join.clone()).await;
    desk.joined().await;

    let marker = dir.join("survived");
    let task = json!({
        "job_id": "long",
        "module_sha": "",
        "args": [],
        "input_names": [],
        "limits": { "memory_mb": 1, "fuel": 1, "timeout_secs": 120 },
        "command": format!("sleep 45; touch '{}'", marker.display())
    });
    let api = |path: &str| desk.client.post(format!("{upstream}/v1/{path}")).bearer_auth(&admin);
    let created: Value = api("tasks").json(&task).send().await.unwrap().json().await.unwrap();

    api(&format!("tasks/{}/ready", created["task_id"])).send().await.unwrap();
    desk.until(|state| state["agent"]["running"] == json!(1)).await;

    let nodes: Value = desk.nodes(&admin).await.json().await.unwrap();
    let old = nodes[0]["key"].as_str().unwrap().to_string();

    assert!(api(&format!("nodes/{old}/revoke")).send().await.unwrap().status().is_success());

    let state = desk.until(|state| state["agent"]["revoked"] == json!(true) && state["agent"]["running"] == json!(0)).await;

    assert_eq!(state["agent"]["joined"], json!(false));
    assert!(state["agent"]["message"].as_str().unwrap().contains("revoked"), "{state}");
    assert!(!marker.exists());

    desk.control(Method::POST, "leave", json!({})).await;
    desk.control(Method::POST, "join", join).await;
    desk.joined().await;

    let nodes: Value = desk.nodes(&admin).await.json().await.unwrap();

    assert_ne!(nodes[0]["key"], json!(old));

    desk.close().await;
    host.close().await;
    let _ = std::fs::remove_dir_all(host_dir);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_cluster_needs_an_owner() {
    let dir = folder("owner");
    let desk = open(&dir).await;

    for body in [
        json!({ "shared": false }),
        json!({ "shared": false, "owner": { "email": "ana", "password": PASSWORD } }),
        json!({ "shared": false, "owner": { "email": "ana@example.com", "password": "short" } }),
    ] {
        let (status, _) = desk.control(Method::POST, "server", body).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    let state = desk.state().await;

    assert_eq!((&state["mode"], &state["cluster"]), (&Value::Null, &Value::Null));

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cluster_without_an_owner_comes_back_and_gets_one() {
    let dir = folder("legacy");
    let token = cluster::create_token();
    let old = json!({ "mode": "server", "server": { "token": token, "shared": false }, "agent": null });

    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), old.to_string()).unwrap();

    let desk = open(&dir).await;
    let state = desk.state().await;

    assert_eq!((&state["mode"], &state["token"]), (&json!("server"), &json!(token)));
    assert_eq!(state["cluster"], json!({ "email": null }));
    assert_eq!(desk.nodes(&token).await.status(), StatusCode::OK);

    let (_, state) = desk.control(Method::POST, "server", new_server()).await;

    assert_eq!(state["token"], json!(token));
    assert_eq!(state["cluster"]["email"], json!("ana@example.com"));

    desk.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_signs_in_and_out_while_the_machine_works() {
    let (host_dir, dir) = (folder("sign-host"), folder("sign-agent"));
    let host = open(&host_dir).await;

    host.control(Method::POST, "server", new_server()).await;

    let upstream = host.session.lock().unwrap().upstream().unwrap();
    let desk = open(&dir).await;
    let owner = |password: &str| json!({ "address": upstream, "owner": { "email": "ana@example.com", "password": password } });

    let (status, answer) = desk.control(Method::POST, "sign-in", owner("a wrong password")).await;

    assert_eq!((status, &answer["detail"]), (StatusCode::BAD_REQUEST, &json!("wrong email or password")));

    let (status, state) = desk.control(Method::POST, "sign-in", owner(PASSWORD)).await;
    let session = state["token"].as_str().unwrap().to_string();

    assert_eq!((status, &state["signed_in"]), (StatusCode::OK, &json!(true)));
    assert_eq!(desk.nodes(&session).await.status(), StatusCode::OK);

    let (_, state) = desk.control(Method::POST, "sign-out", json!({})).await;

    assert_eq!((&state["mode"], &state["token"]), (&json!("agent"), &Value::Null));

    desk.close().await;
    host.close().await;
    let _ = std::fs::remove_dir_all(host_dir);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_strangers_and_bad_input() {
    let dir = folder("refuse");
    let desk = open(&dir).await;
    let stranger = desk.client.get(format!("{}/desktop/state", desk.base)).send().await.unwrap();

    assert_eq!(stranger.status(), StatusCode::FORBIDDEN);

    let token = cluster::create_token();

    for (address, token) in [
        ("example.com", token.as_str()),
        ("ftp://example.com", &token),
        ("http://me:secret@example.com", &token),
        ("http://127.0.0.1:1", "short"),
    ] {
        let (status, _) = desk.control(Method::POST, "join", json!({ "address": address, "token": token })).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{address}");
    }

    assert!(!dir.join("settings.json").exists());

    let page = desk.client.get(&desk.base).send().await.unwrap();

    assert!(page.headers().contains_key("content-security-policy"));
    assert_eq!(page.text().await.unwrap(), "<html>");
    assert_eq!(desk.client.get(format!("{}/missing", desk.base)).send().await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_while_a_change_waits_for_a_silent_server() {
    let dir = folder("silent");
    let desk = open(&dir).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = format!("http://{}", listener.local_addr().unwrap());
    let held = tokio::spawn(async move {
        let mut open = Vec::new();

        while let Ok((socket, _)) = listener.accept().await {
            open.push(socket);
        }
    });
    let token = cluster::create_token();

    desk.control(Method::POST, "join", json!({ "address": silent, "token": token })).await;

    assert_eq!(desk.nodes(&token).await.status(), StatusCode::BAD_GATEWAY);

    let body = json!({ "address": silent, "owner": { "email": "ana@example.com", "password": PASSWORD } });
    let sign_in = desk.client.post(format!("{}/desktop/sign-in", desk.base)).header(KEY_HEADER, KEY).json(&body);
    let waiting = tokio::spawn(sign_in.send());

    tokio::time::sleep(Duration::from_secs(1)).await;

    let config = desk.client.get(format!("{}/config", desk.base)).timeout(Duration::from_secs(2)).send().await.unwrap();

    assert_eq!(config.json::<Value>().await.unwrap()["server"], json!(silent));
    assert!(!waiting.is_finished());

    held.abort();
    let _ = waiting.await;
    desk.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_only_the_hashed_assets() {
    let dir = folder("cache");
    let desk = open(&dir).await;

    for (path, kept) in [("/_next/static/app.js", true), ("/dashboard/nodes", false), ("/config", false)] {
        let answer = desk.client.get(format!("{}{path}", desk.base)).send().await.unwrap();
        let cache = answer.headers()["cache-control"].to_str().unwrap();

        assert_eq!(cache.contains("immutable"), kept, "{path}");
        assert_eq!(cache == "no-store", !kept, "{path}");
    }

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn deletes_the_old_work_of_earlier_runs() {
    let dir = folder("work");
    let left = dir.join("work.old-left");

    std::fs::create_dir_all(dir.join("work/task")).unwrap();
    std::fs::create_dir_all(&left).unwrap();

    let desk = open(&dir).await;

    assert!(!dir.join("work").exists());

    let deadline = Instant::now() + PATIENCE;

    while std::fs::read_dir(&dir).unwrap().count() > 0 {
        assert!(Instant::now() < deadline, "the old work is still there");

        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    desk.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn finds_tools_when_opened_from_the_desktop() {
    let path = crate::search_path("/usr/bin:/usr/local/bin".into());

    assert_eq!(path, "/usr/bin:/usr/local/bin:/opt/homebrew/bin");
}

#[test]
fn keeps_the_state_of_the_previous_identifier() {
    let root = folder("identifier");
    let previous = root.join("io.actionplatform.synapse");
    let current = root.join("dev.synapsecloud.synapse");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("settings.json"), "{}").unwrap();

    assert_eq!(data_dir(current.clone()), current);
    assert!(current.join("settings.json").is_file());
    assert!(!previous.exists());
}

#[test]
fn offers_only_the_lan_addresses() {
    let interface = |name: &str, address: [u8; 4], up: bool, point_to_point: bool| Interface {
        name: name.into(),
        address: address.into(),
        up,
        point_to_point,
    };
    let interfaces = [
        interface("utun4", [10, 5, 0, 2], true, true),
        interface("NordLynx", [10, 5, 0, 3], true, false),
        interface("lo0", [127, 0, 0, 1], true, false),
        interface("docker0", [172, 17, 0, 1], true, false),
        interface("vEthernet (WSL)", [172, 20, 0, 1], true, false),
        interface("en5", [192, 168, 3, 3], false, false),
        interface("en7", [169, 254, 1, 1], true, false),
        interface("en8", [8, 8, 8, 8], true, false),
        interface("Ethernet", [10, 0, 0, 7], true, false),
        interface("en0", [192, 168, 1, 5], true, false),
    ];

    assert_eq!(lan_addresses(&interfaces), [[192, 168, 1, 5], [10, 0, 0, 7]].map(std::net::Ipv4Addr::from));
    assert!(lan_addresses(&interfaces[..8]).is_empty());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn only_the_user_reads_the_token() {
    use std::os::unix::fs::PermissionsExt;

    let dir = folder("mode");
    let desk = open(&dir).await;

    desk.control(Method::POST, "server", new_server()).await;

    let mode = std::fs::metadata(dir.join("settings.json")).unwrap().permissions().mode();

    assert_eq!(mode & 0o777, 0o600);

    desk.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_window_touches_docker() {
    let dir = folder("docker");
    let desk = open(&dir).await;
    let call = |method| desk.client.request(method, format!("{}/desktop/docker", desk.base));

    let looked = call(Method::GET).send().await.unwrap();
    let asked = call(Method::POST).json(&json!({ "action": "install" })).send().await.unwrap();

    assert_eq!((looked.status(), asked.status()), (StatusCode::FORBIDDEN, StatusCode::FORBIDDEN));

    let shown: Value = call(Method::GET).header(KEY_HEADER, KEY).send().await.unwrap().json().await.unwrap();

    assert_eq!(shown["os"], json!(std::env::consts::OS));
    assert!(["missing", "stopped", "running"].contains(&shown["state"].as_str().unwrap()));

    desk.close().await;
    let _ = std::fs::remove_dir_all(dir);
}
