use std::fmt::Write;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use synapse_core::jobs::Queue;
use synapse_core::journal::Backlog;

use crate::{App, Common};

const SECONDS: &[f64] = &[0.0001, 0.0005, 0.001, 0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 5.0, 10.0, 30.0];
const CHANGES: &[f64] = &[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0];
const MILLION: f64 = 1e6;
const TEXT: &str = "text/plain; version=0.0.4";

/// How often a value fell under each bound, and the sum of the values.
pub struct Histogram {
    bounds: &'static [f64],
    counts: Vec<AtomicU64>,
    sum_millionths: AtomicU64,
}

impl Histogram {
    fn new(bounds: &'static [f64]) -> Self {
        Self {
            bounds,
            counts: (0..=bounds.len()).map(|_| AtomicU64::default()).collect(),
            sum_millionths: AtomicU64::default(),
        }
    }

    fn add(&self, value: f64) {
        let place = self.bounds.partition_point(|bound| *bound < value);

        self.counts[place].fetch_add(1, Ordering::Relaxed);
        self.sum_millionths.fetch_add((value * MILLION) as u64, Ordering::Relaxed);
    }

    pub fn time(&self, elapsed: Duration) {
        self.add(elapsed.as_secs_f64());
    }

    pub fn count(&self, number: usize) {
        self.add(number as f64);
    }

    fn write(&self, text: &mut String, name: &str, help: &str) {
        let mut total = 0;

        head(text, name, help, "histogram");

        for (bound, count) in self.bounds.iter().zip(&self.counts) {
            total += count.load(Ordering::Relaxed);

            let _ = writeln!(text, "{name}_bucket{{le=\"{bound}\"}} {total}");
        }

        total += self.counts[self.bounds.len()].load(Ordering::Relaxed);

        let sum = self.sum_millionths.load(Ordering::Relaxed) as f64 / MILLION;
        let _ = writeln!(text, "{name}_bucket{{le=\"+Inf\"}} {total}\n{name}_sum {sum}\n{name}_count {total}");
    }
}

/// How many of something are open now.
#[derive(Clone, Default)]
pub struct Gauge(Arc<AtomicI64>);

/// Counts as open until it is dropped.
pub struct Open(Gauge);

impl Gauge {
    pub fn enter(&self) -> Open {
        self.0.fetch_add(1, Ordering::Relaxed);

        Open(self.clone())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0 .0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What the server spends its time on. Nothing here names a cluster.
pub struct Metrics {
    pub lock_wait: Histogram,
    pub lock_hold: Histogram,
    pub batch: Histogram,
    pub commit: Histogram,
    pub reap: Histogram,
    pub work_streams: Gauge,
    pub log_streams: Gauge,
    refusals: [(StatusCode, AtomicU64); 4],
}

impl Default for Metrics {
    fn default() -> Self {
        let refused = [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::INSUFFICIENT_STORAGE,
        ];

        Self {
            lock_wait: Histogram::new(SECONDS),
            lock_hold: Histogram::new(SECONDS),
            batch: Histogram::new(CHANGES),
            commit: Histogram::new(SECONDS),
            reap: Histogram::new(SECONDS),
            work_streams: Gauge::default(),
            log_streams: Gauge::default(),
            refusals: refused.map(|status| (status, AtomicU64::default())),
        }
    }
}

fn head(text: &mut String, name: &str, help: &str, kind: &str) {
    let _ = writeln!(text, "# HELP {name} {help}\n# TYPE {name} {kind}");
}

fn gauge(text: &mut String, name: &str, help: &str, value: f64) {
    head(text, name, help, "gauge");

    let _ = writeln!(text, "{name} {value}");
}

impl Metrics {
    /// Counts an answer that tells of a server in trouble.
    pub fn answered(&self, status: StatusCode) {
        if let Some((_, count)) = self.refusals.iter().find(|(refused, _)| *refused == status) {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn text(&self, backlog: &Backlog, queue: &Queue, clusters: usize, parts: Option<usize>) -> String {
        let mut text = String::new();
        let out = &mut text;

        self.lock_wait.write(out, "synapse_lock_wait_seconds", "Wait for the lock of a cluster.");
        self.lock_hold.write(out, "synapse_lock_hold_seconds", "Time that the lock of a cluster is held.");
        self.batch.write(out, "synapse_journal_batch_changes", "Changes saved in one batch.");
        self.commit.write(out, "synapse_journal_commit_seconds", "Time to save one batch, with its retries.");
        self.reap.write(out, "synapse_reap_seconds", "Time of one pass over every cluster.");

        gauge(out, "synapse_journal_waiting_changes", "Changes not saved yet.", backlog.changes as f64);
        gauge(out, "synapse_journal_waiting_bytes", "Bytes of the changes not saved yet.", backlog.bytes as f64);
        gauge(out, "synapse_journal_oldest_seconds", "Age of the oldest change not saved yet.", backlog.age.as_secs_f64());
        gauge(out, "synapse_clusters", "Clusters in memory.", clusters as f64);

        if let Some(parts) = parts {
            gauge(out, "synapse_parts", "Parts of the state that this server answers for.", parts as f64);
        }

        gauge(out, "synapse_nodes", "Agents that the server knows.", queue.nodes as f64);
        gauge(out, "synapse_tasks_pending", "Tasks that wait for a node.", queue.pending as f64);
        gauge(out, "synapse_tasks_running", "Tasks that run.", queue.running as f64);
        gauge(
            out,
            "synapse_oldest_pending_seconds",
            "Wait of the task that has been ready for longest.",
            queue.oldest.as_secs_f64(),
        );

        head(out, "synapse_streams", "Open gRPC streams.", "gauge");

        for (kind, open) in [("work", &self.work_streams), ("log", &self.log_streams)] {
            let _ = writeln!(out, "synapse_streams{{kind=\"{kind}\"}} {}", open.0.load(Ordering::Relaxed));
        }

        head(out, "synapse_refused_requests_total", "Requests answered with a status that tells of trouble.", "counter");

        for (status, count) in &self.refusals {
            let count = count.load(Ordering::Relaxed);
            let _ = writeln!(out, "synapse_refused_requests_total{{status=\"{}\"}} {count}", status.as_u16());
        }

        head(out, "synapse_dropped_reports_total", "Error reports dropped because too many waited.", "counter");

        let _ = writeln!(out, "synapse_dropped_reports_total {}", synapse_telemetry::dropped());

        text
    }
}

fn allowed(token: &str, headers: &HeaderMap) -> bool {
    let given = headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok()).and_then(|value| value.strip_prefix("Bearer "));

    given.is_some_and(|given| Sha256::digest(given) == Sha256::digest(token))
}

pub async fn read(State(app): State<App>, headers: HeaderMap) -> Response {
    answer(&app, std::slice::from_ref(&app), None, &headers).await
}

/// The metrics for the operator, who set the token when the server started. The tokens of the clusters do not open them.
pub async fn answer(common: &Common, states: &[App], parts: Option<usize>, headers: &HeaderMap) -> Response {
    let Some(token) = &common.metrics_token else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if !allowed(token, headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let mut queue = Queue::default();
    let mut backlog = Backlog::default();
    let mut clusters = 0;

    for app in states {
        backlog.add(&app.journal.backlog());

        for (id, slot) in app.clusters.all() {
            if let Some(cluster) = slot.lock().get(&id) {
                queue.add(cluster);
                clusters += 1;
            }

            tokio::task::yield_now().await;
        }
    }

    let text = common.metrics.text(&backlog, &queue, clusters, parts);

    ([(CONTENT_TYPE, TEXT)], text).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_histogram_counts_each_value_under_every_larger_bound() {
        let histogram = Histogram::new(&[1.0, 2.0]);
        let mut text = String::new();

        for number in [1, 2, 2, 9] {
            histogram.count(number);
        }

        histogram.write(&mut text, "sizes", "Sizes.");

        for line in [
            "sizes_bucket{le=\"1\"} 1",
            "sizes_bucket{le=\"2\"} 3",
            "sizes_bucket{le=\"+Inf\"} 4",
            "sizes_sum 14",
            "sizes_count 4",
        ] {
            assert!(text.lines().any(|found| found == line), "{line}: {text}");
        }
    }

    #[test]
    fn a_stream_counts_until_it_ends() {
        let gauge = Gauge::default();
        let open = gauge.enter();

        assert_eq!(gauge.0.load(Ordering::Relaxed), 1);

        drop(open);

        assert_eq!(gauge.0.load(Ordering::Relaxed), 0);
    }
}
