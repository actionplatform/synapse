mod common;

use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{admin, database, query, Server};
use synapse_protocol::{Client, NewTask};
use synapse_server::{Limits, Storage, MIB};

const PAUSE: Duration = Duration::from_millis(5);
const FILES: u64 = 64;
const FILE_BYTES: u64 = 16 * MIB;

fn limits() -> Limits {
    Limits {
        cluster_bytes: 1 << 40,
        total_bytes: 1 << 40,
        cluster_tasks: 10_000_000,
        total_tasks: 10_000_000,
        cluster_jobs: 1_000_000,
        ..Limits::default()
    }
}

/// The memory that this process holds, in MiB.
fn resident() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));

    line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or_default() >> 10
}

fn noise(seed: u64) -> Vec<u8> {
    let mut state = seed + 1;

    (0..FILE_BYTES / 8)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;

            state.to_le_bytes()
        })
        .collect()
}

/// Starts a server on a state that is there, and tells how long it took and what it holds.
fn measure(name: &str, storage: &Storage) -> Server {
    let before = resident();
    let started = Instant::now();
    let server = Server::start(storage.clone(), limits());

    while synapse_protocol::ready(&server.base).is_err() {
        sleep(PAUSE);
    }

    println!("start with {name}: {:?}, {} MiB more", started.elapsed(), resident().saturating_sub(before));

    server
}

#[test]
#[ignore = "measures the start of a server with many rows and 1 GiB of files"]
fn start_time() {
    let storage = database();

    let Storage::Postgres(_) = &storage else {
        eprintln!("skipped: SYNAPSE_TEST_DATABASE_URL is not set");

        return;
    };

    let server = Server::start(storage.clone(), limits());
    let owner = admin(&server.base);

    server.stop();

    let spec = NewTask {
        job_id: "job".into(),
        command: Some("true".into()),
        ..NewTask::default()
    };
    let spec = serde_json::to_string(&spec).unwrap();
    let mut rows = 0;

    for total in [1_000, 100_000, 1_000_000] {
        query(
            &storage,
            &format!(
                "INSERT INTO jobs (cluster_id, id) SELECT clusters.id, 'job-' || number \
                 FROM clusters, generate_series({rows} / 100, ({total} - 1) / 100) AS number ON CONFLICT DO NOTHING; \
                 INSERT INTO tasks (cluster_id, id, job_id, spec, status, changed_at) \
                 SELECT clusters.id, number, 'job-' || (number - 1) / 100, \
                 replace('{spec}', '\"job\"', '\"job-' || (number - 1) / 100 || '\"')::json, 'done', now() \
                 FROM clusters, generate_series({rows} + 1, {total}) AS number"
            ),
        );
        rows = total;

        measure(&format!("{total} tasks"), &storage).stop();
    }

    query(&storage, "DELETE FROM jobs");

    let server = Server::start(storage.clone(), limits());
    let owner = Client::new(&server.base, owner.token()).unwrap();
    let files: Vec<String> = (0..FILES).map(|seed| owner.put_module(noise(seed)).unwrap().sha).collect();

    server.stop();

    let server = measure(&format!("{} MiB of files", FILES * FILE_BYTES / MIB), &storage);
    let owner = Client::new(&server.base, owner.token()).unwrap();

    for name in ["first", "second"] {
        let started = Instant::now();

        assert_eq!(owner.get_module(&files[0]).unwrap().len() as u64, FILE_BYTES);

        println!("{name} read of a file of {} MiB: {:?}", FILE_BYTES / MIB, started.elapsed());
    }

    server.stop();
}
