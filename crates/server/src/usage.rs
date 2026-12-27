use std::collections::VecDeque;
use std::time::{Duration, Instant};

use axum::extract::{Extension, Query, State};
use axum::Json;
use serde::Deserialize;
use synapse_protocol::{Sample, Usage, UsageResponse, USAGE_SECS};

use crate::auth::Caller;
use crate::limits::Denied;
use crate::{App, NOT_YOURS};

const HISTORY: usize = 60;
const FRESH: Duration = Duration::from_secs(USAGE_SECS * 4);

/// The last reports of a node, kept in memory only.
#[derive(Default)]
pub struct Meter {
    last: Option<(Instant, Usage)>,
    history: VecDeque<Sample>,
}

impl Meter {
    fn record(&mut self, usage: Usage, now: Instant) {
        if self.last.as_ref().is_some_and(|(at, _)| now.duration_since(*at) > FRESH) {
            self.history.clear();
        }

        if self.history.len() == HISTORY {
            self.history.pop_front();
        }

        self.history.push_back(Sample {
            cpu_percent: usage.cpu_percent,
            memory_used_mb: usage.memory_used_mb,
        });
        self.last = Some((now, usage));
    }

    pub fn last(&self, now: Instant) -> Option<&Usage> {
        self.last.as_ref().filter(|(at, _)| now.duration_since(*at) <= FRESH).map(|(_, usage)| usage)
    }

    pub fn read(&self, now: Instant) -> (Option<Usage>, Vec<Sample>) {
        match &self.last {
            Some((at, usage)) if now.duration_since(*at) <= FRESH => {
                (Some(usage.clone()), self.history.iter().copied().collect())
            }
            _ => (None, Vec::new()),
        }
    }
}

fn bounded(usage: Usage) -> Usage {
    Usage {
        cpu_percent: usage.cpu_percent.filter(|percent| percent.is_finite()).map(|percent| percent.clamp(0.0, 100.0)),
        memory_used_mb: usage.memory_used_mb.min(usage.memory_total_mb),
        disk_free_mb: usage.disk_free_mb.zip(usage.disk_total_mb).map(|(free, total)| free.min(total)),
        ..usage
    }
}

#[derive(Deserialize)]
pub struct UsageQuery {
    agent_id: String,
}

pub async fn report(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<UsageQuery>,
    Json(usage): Json<Usage>,
) -> Result<Json<UsageResponse>, Denied> {
    let mut store = app.lock();
    let cluster = store.get_mut(&caller.cluster).ok_or(NOT_YOURS)?;

    if !cluster.owns(caller.key.as_deref(), &query.agent_id) {
        return Err(NOT_YOURS);
    }

    let agent = cluster.agents.get_mut(&query.agent_id).ok_or(NOT_YOURS)?;

    agent.request.on_battery = usage.on_battery;
    agent.meter.record(bounded(usage), Instant::now());

    Ok(Json(UsageResponse {
        limits: agent.rules.limits.clone(),
        install: agent.rules.order(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(cpu_percent: f32) -> Usage {
        Usage {
            cpu_percent: Some(cpu_percent),
            memory_used_mb: 10,
            memory_total_mb: 20,
            ..Usage::default()
        }
    }

    #[test]
    fn only_the_latest_samples_are_kept() {
        let mut meter = Meter::default();
        let now = Instant::now();

        for step in 0..HISTORY + 5 {
            meter.record(usage(step as f32), now);
        }

        let (last, history) = meter.read(now);

        assert_eq!(last.unwrap().cpu_percent, Some((HISTORY + 4) as f32));
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[0].cpu_percent, Some(5.0));
    }

    #[test]
    fn a_silent_node_has_no_data_and_starts_a_new_history() {
        let mut meter = Meter::default();
        let start = Instant::now();
        let later = start + FRESH + Duration::from_secs(1);

        meter.record(usage(1.0), start);

        assert_eq!(meter.read(later), (None, Vec::new()));

        meter.record(usage(2.0), later);

        assert_eq!(meter.read(later).1.len(), 1);
    }

    #[test]
    fn impossible_values_are_bounded() {
        let bad = Usage {
            cpu_percent: Some(f32::NAN),
            memory_used_mb: 30,
            memory_total_mb: 20,
            disk_free_mb: Some(9),
            disk_total_mb: None,
            slots: 1,
            on_battery: None,
        };
        let kept = bounded(bad);

        assert_eq!(kept.cpu_percent, None);
        assert_eq!(kept.memory_used_mb, 20);
        assert_eq!(kept.disk_free_mb, None);
        assert_eq!(bounded(usage(250.0)).cpu_percent, Some(100.0));
    }
}
