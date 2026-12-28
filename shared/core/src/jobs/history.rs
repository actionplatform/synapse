use std::collections::{BTreeSet, HashMap};
use std::ops::Bound;
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};
use synapse_protocol::TaskInfo;

use super::away::Away;
use crate::state::millis;

pub const STAGING: usize = 0;
pub const PENDING: usize = 1;
pub const RUNNING: usize = 2;
pub const DONE: usize = 3;
pub const FAILED: usize = 4;

const PAGE: usize = 50;
const MAX_PAGE: usize = 100;
const MAX_NEWER: usize = 1000;
const LOG_CHUNK: usize = 32 << 10;
const MAX_LOG_CHUNK: usize = 128 << 10;

/// The totals of one job, kept up to date as its tasks change.
pub struct JobStat {
    pub created: u64,
    pub started: Option<u64>,
    pub updated: u64,
    pub counts: [usize; 5],
    pub tasks: BTreeSet<u64>,
    /// The application that sent it, or nothing when the owner did.
    pub application: Option<String>,
    /// The turn in which a node last took one of its tasks, or in which it came.
    pub turn: u64,
    /// What is known of the tasks while only the database has them. `tasks` is empty then.
    pub away: Option<Box<Away>>,
    /// When somebody last asked for the tasks.
    pub visited: Option<Instant>,
    /// Whether the database refused a part of it, so only memory has the whole.
    pub unsaved: bool,
}

impl JobStat {
    fn new(created: u64, application: Option<&str>, turn: u64) -> Self {
        Self {
            created,
            started: None,
            updated: created,
            counts: [0; 5],
            tasks: BTreeSet::new(),
            application: application.map(str::to_string),
            turn,
            away: None,
            visited: None,
            unsaved: false,
        }
    }

    pub fn total(&self) -> usize {
        self.away.as_ref().map_or(self.tasks.len(), |away| away.tasks)
    }

    fn newest(&self) -> Option<u64> {
        self.away.as_ref().map(|away| away.newest).or(self.tasks.last().copied())
    }

    pub fn status(&self) -> &'static str {
        if self.counts[RUNNING] > 0 {
            "running"
        } else if self.counts[STAGING] + self.counts[PENDING] > 0 {
            "queued"
        } else if self.counts[FAILED] > 0 {
            "failed"
        } else {
            "done"
        }
    }

    pub fn finished(&self) -> Option<u64> {
        matches!(self.status(), "done" | "failed").then_some(self.updated)
    }

    fn duration(&self, now: u64) -> Option<u64> {
        let end = self.finished().unwrap_or(now);

        self.started.map(|started| end.saturating_sub(started))
    }

    pub fn summary(&self, id: &str) -> JobSummary {
        JobSummary {
            id: id.to_string(),
            status: self.status(),
            total: self.total(),
            completed: self.counts[DONE],
            running: self.counts[RUNNING],
            failed: self.counts[FAILED],
            queued: self.counts[STAGING] + self.counts[PENDING],
            created_ms: self.created,
            started_ms: self.started,
            finished_ms: self.finished(),
            application: self.application.clone(),
            request_key: None,
            command: None,
            nodes: Vec::new(),
        }
    }
}

/// Jobs by the time of their creation.
type Order = BTreeSet<(u64, String)>;

/// The jobs of a cluster, ordered by creation.
#[derive(Default)]
pub struct Jobs {
    stats: HashMap<String, JobStat>,
    order: Order,
    /// The jobs in each status.
    statuses: HashMap<&'static str, Order>,
    /// The jobs that each application sent.
    senders: HashMap<String, Order>,
    /// The jobs whose tasks all ended, by the time of the last change.
    finished: BTreeSet<(u64, String)>,
    /// Those of them whose tasks are in memory.
    here: BTreeSet<(u64, String)>,
    /// The tasks that only the database has, and what they count in the storage.
    away: (usize, u64),
    /// The jobs by their newest task.
    newest: BTreeSet<(u64, String)>,
    turn: u64,
}

impl Jobs {
    pub fn len(&self) -> usize {
        self.stats.len()
    }

    pub fn contains(&self, job: &str) -> bool {
        self.stats.contains_key(job)
    }

    pub fn get(&self, job: &str) -> Option<&JobStat> {
        self.stats.get(job)
    }

    /// The jobs that an application sent.
    pub fn of<'a>(&'a self, application: &'a str) -> impl Iterator<Item = &'a str> {
        self.stats.iter().filter(move |(_, stat)| stat.application.as_deref() == Some(application)).map(|(id, _)| id.as_str())
    }

    pub fn finished(&self) -> impl Iterator<Item = (u64, &str)> {
        self.finished.iter().map(|(updated, job)| (*updated, job.as_str()))
    }

    pub(super) fn here(&self) -> impl Iterator<Item = (u64, &str)> {
        self.here.iter().map(|(updated, job)| (*updated, job.as_str()))
    }

    pub fn away_tasks(&self) -> usize {
        self.away.0
    }

    pub fn away_bytes(&self) -> u64 {
        self.away.1
    }

    pub fn is_away(&self, job: &str) -> bool {
        self.stats.get(job).is_some_and(|stat| stat.away.is_some())
    }

    /// Answers whether the tasks of a job are only in the database. Those that are here stay for a while.
    pub fn visit(&mut self, job: &str) -> bool {
        let Some(stat) = self.stats.get_mut(job) else {
            return false;
        };

        stat.visited = Some(Instant::now());

        stat.away.is_some()
    }

    /// Keeps the tasks of a job in memory for as long as the job lives.
    pub(crate) fn unsaved(&mut self, job: &str) {
        if let Some(stat) = self.stats.get_mut(job) {
            stat.unsaved = true;
        }
    }

    /// Forgets the tasks of a finished job, and answers which they were.
    pub(super) fn leave(&mut self, job: &str, away: Away) -> BTreeSet<u64> {
        let Some(stat) = self.stats.get_mut(job).filter(|stat| stat.away.is_none()) else {
            return BTreeSet::new();
        };

        self.here.remove(&(stat.updated, job.to_string()));
        self.away = (self.away.0 + away.tasks, self.away.1 + away.weight);
        stat.away = Some(Box::new(away));

        std::mem::take(&mut stat.tasks)
    }

    /// Makes place for the tasks of a job that come back, and answers when the job was created.
    pub(super) fn come_back(&mut self, job: &str) -> Option<u64> {
        if !self.is_away(job) {
            return None;
        }

        self.remove(job).map(|stat| stat.created)
    }

    /// Adds a finished job whose tasks are only in the database.
    pub(super) fn restore(
        &mut self,
        job: &str,
        application: Option<String>,
        counts: [usize; 5],
        (started, updated): (Option<u64>, u64),
        away: Away,
    ) {
        let place = (updated, job.to_string());

        self.remove(job);

        let stat = JobStat {
            started,
            counts,
            ..JobStat::new(updated, application.as_deref(), self.turn)
        };

        self.order.insert(place.clone());
        self.statuses.entry(stat.status()).or_default().insert(place.clone());
        self.finished.insert(place.clone());
        self.newest.insert((away.newest, job.to_string()));

        if let Some(application) = application {
            self.senders.entry(application).or_default().insert(place);
        }

        self.stats.insert(job.to_string(), stat);
        self.leave(job, away);
    }

    /// The jobs that got a task last, those of one application when it asks.
    pub fn recent<'a>(&'a self, application: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        self.newest
            .iter()
            .rev()
            .map(|(_, job)| job.as_str())
            .filter(move |job| application.is_none() || self.stats[*job].application.as_deref() == application)
    }

    pub fn add(&mut self, job: &str, task: u64, created: u64, application: Option<&str>) {
        let stat = self.stats.entry(job.to_string()).or_insert_with(|| {
            let stat = JobStat::new(created, application, self.turn);
            let place = (created, job.to_string());

            self.order.insert(place.clone());
            self.statuses.entry(stat.status()).or_default().insert(place.clone());

            if let Some(application) = application {
                self.senders.entry(application.to_string()).or_default().insert(place);
            }

            stat
        });

        if let Some(newest) = stat.tasks.last() {
            self.newest.remove(&(*newest, job.to_string()));
        }

        stat.tasks.insert(task);

        if let Some(newest) = stat.tasks.last() {
            self.newest.insert((*newest, job.to_string()));
        }
    }

    pub fn turn(&self, job: &str) -> u64 {
        self.stats.get(job).map_or(0, |stat| stat.turn)
    }

    /// Puts a job behind the others, because a node takes one of its tasks.
    pub fn served(&mut self, job: &str) {
        self.turn += 1;

        if let Some(stat) = self.stats.get_mut(job) {
            stat.turn = self.turn;
        }
    }

    pub fn created_at(&mut self, job: &str, created: u64) {
        let Some(stat) = self.stats.get_mut(job) else {
            return;
        };

        let old = (stat.created, job.to_string());
        let new = (created, job.to_string());
        let sender = match &stat.application {
            Some(application) => self.senders.get_mut(application),
            None => None,
        };

        stat.created = created;

        for order in [Some(&mut self.order), self.statuses.get_mut(stat.status()), sender].into_iter().flatten() {
            order.remove(&old);
            order.insert(new.clone());
        }
    }

    /// Counts a task in its new state, and answers whether every task of the job ended.
    pub fn moved(&mut self, job: &str, from: Option<usize>, to: usize, started: Option<u64>, changed: u64) -> bool {
        let Some(stat) = self.stats.get_mut(job) else {
            return false;
        };

        let place = (stat.updated, job.to_string());

        self.finished.remove(&place);
        self.here.remove(&place);

        let before = stat.status();

        if let Some(from) = from {
            stat.counts[from] = stat.counts[from].saturating_sub(1);
        }

        stat.counts[to] += 1;
        stat.started = stat.started.into_iter().chain(started).min();
        stat.updated = stat.updated.max(changed);

        let after = stat.status();

        if before != after {
            let place = (stat.created, job.to_string());

            if let Some(order) = self.statuses.get_mut(before) {
                order.remove(&place);
            }

            self.statuses.entry(after).or_default().insert(place);
        }

        let Some(updated) = stat.finished() else {
            return false;
        };

        self.here.insert((updated, job.to_string()));

        self.finished.insert((updated, job.to_string()))
    }

    pub fn remove(&mut self, job: &str) -> Option<JobStat> {
        let stat = self.stats.remove(job)?;
        let place = (stat.created, job.to_string());

        self.order.remove(&place);

        if let Some(order) = self.statuses.get_mut(stat.status()) {
            order.remove(&place);
        }

        if let Some(application) = &stat.application {
            if let Some(order) = self.senders.get_mut(application) {
                order.remove(&place);

                if order.is_empty() {
                    self.senders.remove(application);
                }
            }
        }

        let ended = (stat.updated, job.to_string());

        self.finished.remove(&ended);
        self.here.remove(&ended);

        if let Some(newest) = stat.newest() {
            self.newest.remove(&(newest, job.to_string()));
        }

        if let Some(away) = &stat.away {
            self.away = (self.away.0 - away.tasks, self.away.1 - away.weight);
        }

        Some(stat)
    }

    /// The shortest list that has every job a query may find, or nothing when there is no such job.
    fn candidates(&self, query: &JobQuery) -> Option<&Order> {
        let status = query.status.as_deref().filter(|status| !status.is_empty());
        let application = query.application.as_deref().filter(|application| !application.is_empty());
        let mut shortest = &self.order;

        if let Some(status) = status {
            shortest = self.statuses.get(status)?;
        }

        if let Some(application) = application {
            let sent = self.senders.get(application)?;

            if sent.len() < shortest.len() {
                shortest = sent;
            }
        }

        Some(shortest)
    }

    /// One page of jobs, newest first unless `order=asc`. `nodes` tells whether a job ran on the asked node.
    pub fn page(&self, query: &JobQuery, ran_on: impl Fn(&JobStat, &str) -> bool) -> JobPage {
        let now = millis(SystemTime::now());
        let limit = query.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE);
        let search = query.search.as_deref().unwrap_or_default().trim().to_lowercase();
        let ascending = query.order.as_deref() == Some("asc");

        let status = query.status.as_deref().unwrap_or_default();
        let workflow = query.workflow.as_deref().unwrap_or_default();
        let node = query.node.as_deref().unwrap_or_default();
        let application = query.application.as_deref().unwrap_or_default();
        let totals =
            !status.is_empty() || !application.is_empty() || !node.is_empty() || query.min_ms.is_some() || query.max_ms.is_some();

        let matching = |(_, id): &(u64, String)| {
            let named = (search.is_empty() || holds(id, &search))
                && (workflow.is_empty() || id == workflow || id.strip_prefix(workflow).is_some_and(|rest| rest.starts_with('-')));

            if !named || !totals {
                return named;
            }

            let stat = &self.stats[id];

            (status.is_empty() || stat.status() == status)
                && (application.is_empty() || stat.application.as_deref() == Some(application))
                && query.min_ms.is_none_or(|min| stat.duration(now).is_some_and(|duration| duration >= min))
                && query.max_ms.is_none_or(|max| stat.duration(now).is_some_and(|duration| duration <= max))
                && (node.is_empty() || ran_on(stat, node))
        };

        let none = Order::new();
        let order = self.candidates(query).unwrap_or(&none);

        let low = Bound::Included((query.from.unwrap_or(0), String::new()));
        let high = match query.to {
            Some(to) => Bound::Excluded((to.saturating_add(1), String::new())),
            None => Bound::Unbounded,
        };

        let cursor = query.cursor.as_deref().and_then(parse_cursor);
        let (low_page, high_page) = match cursor {
            Some(cursor) if ascending => (Bound::Excluded(cursor), high.clone()),
            Some(cursor) => (low.clone(), Bound::Excluded(cursor)),
            None => (low, high),
        };

        let mut found: Vec<&(u64, String)> = if empty(&low_page, &high_page) {
            Vec::new()
        } else if ascending {
            order.range((low_page, high_page)).filter(|key| matching(key)).take(limit + 1).collect()
        } else {
            order.range((low_page, high_page)).rev().filter(|key| matching(key)).take(limit + 1).collect()
        };

        let more = found.len() > limit;

        found.truncate(limit);

        let next_cursor = found.last().filter(|_| more).map(|(created, id)| format!("{created}:{id}"));

        let newer = query.since.as_deref().and_then(parse_cursor).map_or(0, |since| {
            order.range((Bound::Excluded(since), Bound::Unbounded)).filter(|key| matching(key)).take(MAX_NEWER).count()
        });

        JobPage {
            items: found.into_iter().map(|(_, id)| self.stats[id].summary(id)).collect(),
            next_cursor,
            total: self.len(),
            newer,
            now,
        }
    }
}

/// Whether `text` has `part`, which is in lower case, when the case of `text` is ignored.
fn holds(text: &str, part: &str) -> bool {
    if !text.is_ascii() {
        return text.to_lowercase().contains(part);
    }

    part.is_empty() || text.as_bytes().windows(part.len()).any(|window| window.eq_ignore_ascii_case(part.as_bytes()))
}

fn parse_cursor(cursor: &str) -> Option<(u64, String)> {
    let (created, id) = cursor.split_once(':')?;

    Some((created.parse().ok()?, id.to_string()))
}

/// `BTreeSet::range` panics on a range that ends before it starts.
fn empty(low: &Bound<(u64, String)>, high: &Bound<(u64, String)>) -> bool {
    match (low, high) {
        (Bound::Included(low), Bound::Excluded(high)) => low > high,
        (Bound::Excluded(low), Bound::Excluded(high)) => low >= high,
        _ => false,
    }
}

#[derive(Deserialize, Default)]
pub struct JobQuery {
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    pub order: Option<String>,
    pub status: Option<String>,
    pub search: Option<String>,
    pub workflow: Option<String>,
    pub node: Option<String>,
    pub application: Option<String>,
    pub from: Option<u64>,
    pub to: Option<u64>,
    pub min_ms: Option<u64>,
    pub max_ms: Option<u64>,
    pub since: Option<String>,
}

#[derive(Serialize)]
pub struct JobSummary {
    pub id: String,
    pub status: &'static str,
    pub total: usize,
    pub completed: usize,
    pub running: usize,
    pub failed: usize,
    pub queued: usize,
    pub created_ms: u64,
    pub started_ms: Option<u64>,
    pub finished_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_key: Option<String>,
    /// The first line of the command of the first task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The machines that run or ran its tasks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<String>,
}

#[derive(Serialize)]
pub struct JobPage {
    pub items: Vec<JobSummary>,
    pub next_cursor: Option<String>,
    pub total: usize,
    pub newer: usize,
    pub now: u64,
}

#[derive(Serialize)]
pub struct JobDetail {
    #[serde(flatten)]
    pub job: JobSummary,
    pub now: u64,
}

#[derive(Deserialize, Default)]
pub struct TaskQuery {
    pub limit: Option<usize>,
    pub cursor: Option<u64>,
    pub status: Option<String>,
}

impl TaskQuery {
    pub fn limit(&self) -> usize {
        self.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE)
    }

    pub fn accepts(&self, bucket: usize) -> bool {
        match self.status.as_deref().unwrap_or_default() {
            "" => true,
            "queued" => bucket == STAGING || bucket == PENDING,
            "running" => bucket == RUNNING,
            "done" => bucket == DONE,
            "failed" => bucket == FAILED,
            _ => false,
        }
    }
}

#[derive(Serialize)]
pub struct TaskPage {
    pub items: Vec<TaskInfo>,
    pub next_cursor: Option<u64>,
}

#[derive(Deserialize, Default)]
pub struct ChunkQuery {
    pub before: Option<u64>,
    pub bytes: Option<usize>,
    pub after: Option<u64>,
    pub wait: Option<u64>,
    pub from: Option<u64>,
    #[serde(default)]
    pub errors: bool,
}

impl ChunkQuery {
    pub fn size(&self) -> usize {
        self.bytes.unwrap_or(LOG_CHUNK).clamp(1, MAX_LOG_CHUNK)
    }

    /// The position a reader who follows the log has reached.
    pub fn reached(&self) -> Option<u64> {
        if self.before.is_some() || self.errors {
            return None;
        }

        self.from.or(self.after)
    }
}

/// A part of a log. Positions are counted from the start of the whole output.
#[derive(Serialize, Debug, PartialEq)]
pub struct LogChunk {
    pub start: u64,
    pub end: u64,
    pub first: u64,
    /// Where the output ends now.
    pub total: u64,
    pub text: String,
}

/// The lines from `position` on. What does not fit is left for the next request, which starts at `end`.
fn onward(data: &[u8], first: u64, position: u64, size: usize) -> LogChunk {
    let start = usize::try_from(position.saturating_sub(first)).unwrap_or(usize::MAX).min(data.len());
    let mut end = data.len().min(start.saturating_add(size));

    if end < data.len() {
        let line = data[start..end].iter().rposition(|byte| *byte == b'\n');
        let letter = (start + 1..=end).rev().find(|end| data[*end] & 0xC0 != 0x80);

        end = line.map(|line| start + line + 1).or(letter).unwrap_or(end);
    }

    LogChunk {
        start: first + start as u64,
        end: first + end as u64,
        first,
        total: first + data.len() as u64,
        text: String::from_utf8_lossy(&data[start..end]).into_owned(),
    }
}

/// The part of a log that a query asks for. `data` begins at position `first` of the output.
pub fn chunk(data: &[u8], first: u64, query: &ChunkQuery) -> LogChunk {
    let size = query.size();

    if let Some(position) = query.from {
        return onward(data, first, position, size);
    }

    let end = query
        .before
        .map_or(data.len(), |before| usize::try_from(before.saturating_sub(first)).unwrap_or(usize::MAX).min(data.len()));

    let mut start = end.saturating_sub(size);

    if start > 0 && data[start - 1] != b'\n' {
        if let Some(line) = data[start..end].iter().position(|byte| *byte == b'\n').filter(|line| start + line + 1 < end) {
            start += line + 1;
        }
    }

    LogChunk {
        start: first + start as u64,
        end: first + end as u64,
        first,
        total: first + data.len() as u64,
        text: String::from_utf8_lossy(&data[start..end]).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jobs(count: u64) -> Jobs {
        let mut jobs = Jobs::default();

        for number in 0..count {
            let id = format!("job-{number:07}");

            jobs.add(&id, number, 1000 + number / 3, None);
            jobs.moved(&id, None, if number % 10 == 0 { FAILED } else { DONE }, Some(1000), 2000);
        }

        jobs
    }

    fn page(jobs: &Jobs, query: JobQuery) -> JobPage {
        jobs.page(&query, |_, _| false)
    }

    #[test]
    fn walking_the_pages_returns_every_job_once() {
        let jobs = jobs(1000);

        for order in ["desc", "asc"] {
            let mut cursor = None;
            let mut seen = Vec::new();

            loop {
                let found = page(
                    &jobs,
                    JobQuery {
                        limit: Some(7),
                        cursor,
                        order: Some(order.into()),
                        ..JobQuery::default()
                    },
                );

                seen.extend(found.items.into_iter().map(|job| job.id));
                cursor = found.next_cursor;

                if cursor.is_none() {
                    break;
                }
            }

            assert_eq!(seen.len(), 1000);

            seen.sort();
            seen.dedup();

            assert_eq!(seen.len(), 1000);
        }
    }

    #[test]
    fn filters_are_combined_and_new_jobs_are_counted() {
        let mut jobs = jobs(100);
        let first = page(&jobs, JobQuery::default());

        assert_eq!((first.total, first.items.len(), first.items[0].id.as_str()), (100, 50, "job-0000099"));

        let since = format!("{}:{}", first.items[0].created_ms, first.items[0].id);

        jobs.add("wf-1-build", 200, 5000, None);
        jobs.moved("wf-1-build", None, RUNNING, Some(5000), 5000);

        let failed = page(
            &jobs,
            JobQuery {
                status: Some("failed".into()),
                ..JobQuery::default()
            },
        );
        let running = page(
            &jobs,
            JobQuery {
                workflow: Some("wf-1".into()),
                ..JobQuery::default()
            },
        );
        let searched = page(
            &jobs,
            JobQuery {
                search: Some("0042".into()),
                since: Some(since),
                ..JobQuery::default()
            },
        );
        let outside = page(
            &jobs,
            JobQuery {
                from: Some(9000),
                to: Some(10),
                ..JobQuery::default()
            },
        );

        assert_eq!(failed.items.len(), 10);
        assert_eq!((running.items.len(), running.items[0].status), (1, "running"));
        assert_eq!((searched.items.len(), searched.newer), (1, 0));
        assert!(outside.items.is_empty());
        assert_eq!(
            page(
                &jobs,
                JobQuery {
                    since: Some("1033:job-0000099".into()),
                    ..JobQuery::default()
                }
            )
            .newer,
            1
        );
    }

    #[test]
    fn a_filter_finds_what_a_walk_over_every_job_finds() {
        let statuses = ["running", "queued", "failed", "done", "unknown"];
        let applications = [None, Some("one"), Some("two")];
        let mut jobs = Jobs::default();
        let mut buckets = HashMap::new();
        let mut seed = 1u64;

        let mut draw = |most: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);

            (seed >> 33) % most
        };

        for step in 0..3000 {
            let task = draw(120);
            let id = format!("job-{}", task / 2);

            match buckets.get(&task).copied() {
                None => {
                    jobs.add(&id, task, step, applications[task as usize / 2 % 3]);
                    jobs.moved(&id, None, STAGING, None, step);
                    buckets.insert(task, STAGING);
                }
                Some(_) if draw(20) == 0 => {
                    jobs.remove(&id);
                    buckets.remove(&(task / 2 * 2));
                    buckets.remove(&(task / 2 * 2 + 1));
                }
                Some(_) if draw(20) == 0 => jobs.created_at(&id, draw(3000)),
                Some(from) => {
                    let to = draw(5) as usize;

                    jobs.moved(&id, Some(from), to, None, step);
                    buckets.insert(task, to);
                }
            }

            let status = statuses[draw(5) as usize];
            let application = applications[draw(3) as usize];

            let walked: Vec<&str> = jobs
                .order
                .iter()
                .rev()
                .filter(|(_, id)| jobs.stats[id].status() == status)
                .filter(|(_, id)| application.is_none() || jobs.stats[id].application.as_deref() == application)
                .map(|(_, id)| id.as_str())
                .collect();

            let found = page(
                &jobs,
                JobQuery {
                    limit: Some(MAX_PAGE),
                    status: Some(status.into()),
                    application: application.map(str::to_string),
                    ..JobQuery::default()
                },
            );

            assert_eq!(found.items.iter().map(|job| job.id.as_str()).collect::<Vec<_>>(), walked);
        }

        assert_eq!(jobs.statuses.values().map(Order::len).sum::<usize>(), jobs.len());
    }

    #[test]
    fn a_search_ignores_the_case_of_every_letter() {
        for (text, part, found) in [
            ("Nightly-Build", "ly-bu", true),
            ("Nightly-Build", "build", true),
            ("Nightly-Build", "builds", false),
            ("RELATÓRIO", "tório", true),
            ("relatorio", "tório", false),
            ("job", "", true),
        ] {
            assert_eq!(holds(text, part), found, "{text} {part}");
        }
    }

    #[test]
    fn a_log_is_read_backwards_in_whole_lines() {
        let data = b"one\ntwo\nthree\n";
        let last = chunk(
            data,
            100,
            &ChunkQuery {
                before: None,
                bytes: Some(8),
                ..ChunkQuery::default()
            },
        );

        assert_eq!((last.start, last.end, last.text.as_str()), (108, 114, "three\n"));

        let earlier = chunk(
            data,
            100,
            &ChunkQuery {
                before: Some(last.start),
                bytes: Some(64),
                ..ChunkQuery::default()
            },
        );

        assert_eq!((earlier.start, earlier.text.as_str()), (100, "one\ntwo\n"));
    }

    #[test]
    fn a_log_is_read_forward_without_a_gap() {
        let data = "one\ntwo\nééééé\nend".as_bytes();
        let mut position = 0;
        let mut text = String::new();

        while position < 100 + data.len() as u64 {
            let part = chunk(
                data,
                100,
                &ChunkQuery {
                    from: Some(position),
                    bytes: Some(5),
                    ..ChunkQuery::default()
                },
            );

            assert!(part.end > part.start && part.end - part.start <= 5, "{part:?}");
            assert_eq!(part.total, 100 + data.len() as u64);

            text.push_str(&part.text);
            position = part.end;
        }

        assert_eq!(text.as_bytes(), data);
    }

    #[test]
    #[ignore = "builds a million jobs"]
    fn a_page_of_a_million_jobs() {
        let jobs = jobs(1_000_000);

        for (name, query) in [
            ("first page", JobQuery::default()),
            (
                "deep page",
                JobQuery {
                    cursor: Some("1005:job-0000015".into()),
                    ..JobQuery::default()
                },
            ),
            (
                "status filter",
                JobQuery {
                    status: Some("failed".into()),
                    ..JobQuery::default()
                },
            ),
            (
                "status without a match",
                JobQuery {
                    status: Some("running".into()),
                    ..JobQuery::default()
                },
            ),
            (
                "duration without a match",
                JobQuery {
                    min_ms: Some(u64::MAX),
                    ..JobQuery::default()
                },
            ),
            (
                "search with few matches",
                JobQuery {
                    search: Some("JOB-000004".into()),
                    ..JobQuery::default()
                },
            ),
            (
                "search without a match",
                JobQuery {
                    search: Some("nothing".into()),
                    ..JobQuery::default()
                },
            ),
        ] {
            let start = std::time::Instant::now();
            let found = page(&jobs, query);
            let bytes = serde_json::to_vec(&found).unwrap().len();

            println!("{name}: {} items, {bytes} bytes, {:?}", found.items.len(), start.elapsed());
        }
    }
}
