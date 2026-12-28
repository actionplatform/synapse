use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use synapse_protocol::{cluster, identity, Client, Credentials};

const BINARY: &str = env!("CARGO_BIN_EXE_synapse");
const DELAY: Duration = Duration::from_millis(50);
const AWAY: Duration = Duration::from_secs(5);
const FILES: usize = 100;

struct Server {
    process: Child,
    address: String,
    nodes: PathBuf,
}

impl Server {
    fn start() -> Self {
        let address = format!("127.0.0.1:{}", TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port());
        let nodes = std::env::temp_dir().join(format!("synapse-transfers-{}.json", identity::create_nonce()));

        let process = Command::new(BINARY)
            .args(["server", "--bind", &address])
            .env("SYNAPSE_STATE", "memory")
            .env("SYNAPSE_NODES_FILE", &nodes)
            .env_remove("DATABASE_URL")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let until = Instant::now() + Duration::from_secs(30);

        while TcpStream::connect(&address).is_err() {
            assert!(Instant::now() < until, "the server did not start");
            thread::sleep(Duration::from_millis(50));
        }

        Self {
            process,
            address,
            nodes,
        }
    }

    fn owner(&self) -> (Client, String) {
        let token = cluster::create_token();
        let client = Client::new(&format!("http://{}", self.address), &token).unwrap();
        let credentials = Credentials {
            email: format!("owner-{}@example.com", identity::create_nonce()),
            password: "correct horse battery".into(),
        };

        client.create_cluster(&credentials).unwrap();

        (client, token)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_file(&self.nodes);
    }
}

fn forward(mut from: TcpStream, mut to: TcpStream, delay: Duration, away: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut chunk = [0; 16 << 10];

        while let Ok(length @ 1..) = from.read(&mut chunk) {
            thread::sleep(delay);

            if away.load(Ordering::SeqCst) || to.write_all(&chunk[..length]).is_err() {
                break;
            }
        }

        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    });
}

/// A way to the server that delays each answer, and that can be cut.
fn slow(server: &str, away: Arc<AtomicBool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = server.to_string();

    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            if away.load(Ordering::SeqCst) {
                continue;
            }

            let Ok(upstream) = TcpStream::connect(&server) else {
                continue;
            };

            let (Ok(client_copy), Ok(upstream_copy)) = (client.try_clone(), upstream.try_clone()) else {
                continue;
            };

            forward(client, upstream, Duration::ZERO, away.clone());
            forward(upstream_copy, client_copy, DELAY, away.clone());
        }
    });

    format!("http://{address}")
}

fn folder(name: &str, files: usize) -> PathBuf {
    let root = std::env::temp_dir().join(format!("synapse-transfers-{}-{name}", std::process::id()));

    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("in")).unwrap();
    fs::write(root.join("task.wasm"), b"module").unwrap();

    for index in 0..files {
        fs::write(root.join("in").join(format!("{index:04}")), [0; 10 << 10]).unwrap();
    }

    root
}

/// Starts `synapse submit`, and answers once every file was sent.
fn submit(url: &str, token: &str, root: &Path, transfers: usize) -> (Child, impl BufRead, String) {
    let mut process = Command::new(BINARY)
        .args(["submit", "--server", url, "--token", token, "--transfers", &transfers.to_string()])
        .arg("--module")
        .arg(root.join("task.wasm"))
        .arg("--input")
        .arg(root.join("in"))
        .arg("--out")
        .arg(root.join("out"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut output = BufReader::new(process.stdout.take().unwrap());
    let mut line = String::new();

    output.read_line(&mut line).unwrap();
    assert!(line.starts_with("submitted"), "{line}");

    let job = line.split(['(', ',']).find(|part| part.starts_with("job-")).unwrap().to_string();

    (process, output, job)
}

#[test]
fn many_transfers_at_once_take_less_time() {
    let server = Server::start();
    let url = slow(&server.address, Arc::default());
    let root = folder("timed", FILES);

    let times: Vec<Duration> = [1, 4, 8]
        .into_iter()
        .map(|transfers| {
            let (_, token) = server.owner();
            let started = Instant::now();
            let (mut process, _output, _) = submit(&url, &token, &root, transfers);
            let time = started.elapsed();

            process.kill().unwrap();
            process.wait().unwrap();
            let report = format!("{FILES} files, {transfers} at once: {:.2}s\n", time.as_secs_f64());

            std::io::stderr().write_all(report.as_bytes()).unwrap();

            time
        })
        .collect();

    fs::remove_dir_all(root).unwrap();

    assert!(times[1] < times[0] / 2 && times[2] < times[1], "{times:?}");
}

#[test]
fn a_wait_survives_a_server_that_is_away() {
    let server = Server::start();
    let away = Arc::new(AtomicBool::new(false));
    let url = slow(&server.address, away.clone());
    let root = folder("away", 1);
    let (owner, token) = server.owner();
    let (process, mut output, job) = submit(&url, &token, &root, 1);

    away.store(true, Ordering::SeqCst);
    thread::sleep(AWAY);
    away.store(false, Ordering::SeqCst);
    owner.cancel_job(&job).unwrap();

    let mut shown = String::new();
    output.read_to_string(&mut shown).unwrap();

    let ended = process.wait_with_output().unwrap();
    let errors = String::from_utf8_lossy(&ended.stderr);

    fs::remove_dir_all(root).unwrap();

    assert!(errors.contains("trying again") && errors.contains("1 tasks failed"), "{shown}\n{errors}");
}
