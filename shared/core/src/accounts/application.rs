use std::collections::{BTreeMap, HashMap};
use std::time::{Instant, SystemTime};

use http::StatusCode;
use synapse_protocol::application::{valid_name, ApplicationInfo, CreatedApplication, NewApplication, Rules};
use synapse_protocol::cluster;
use synapse_protocol::workflow::{NewStage, NewWorkflow};
use synapse_protocol::NewTask;

use super::sessions::digest;
use crate::jobs::RUNNING;
use crate::journal::Change;
use crate::limits::{refused, Denied, Refused};
use crate::state::{millis, Cluster, Store};
use crate::workflows::OPEN;

const MAX_APPLICATIONS: usize = 100;
const DAY_MS: u64 = 24 * 3600 * 1000;

const NO_APPLICATION: Denied = (StatusCode::NOT_FOUND, "no such application");
const BAD_NAME: Denied = (
    StatusCode::BAD_REQUEST,
    "the name of an application has 1 to 40 letters, digits, '-' and '_', and starts with one of the first two",
);
const TAKEN: Denied = (StatusCode::CONFLICT, "an application has this name");
const TOO_MANY: Denied = (StatusCode::TOO_MANY_REQUESTS, "this cluster has reached its application limit");
const NOT_YOURS: Denied = (StatusCode::CONFLICT, "this job belongs to someone else: choose another id");
const BAD_JOB: Denied = (
    StatusCode::BAD_REQUEST,
    "the id of a job of an application takes letters, digits, '-', '_' and '.', and does not start with 'wf-'",
);

/// A program that uses the cluster with a key of its own.
pub struct Application {
    pub digest: String,
    pub rules: Rules,
    pub created: SystemTime,
    /// The day of `spent_ms`, counted from 1970.
    pub day: u64,
    /// Milliseconds of one CPU that the attempts that ended used that day.
    pub spent_ms: u64,
}

/// An application that sends work, with the rules it had then.
pub struct Signatory {
    name: String,
    rules: Rules,
}

/// What the running attempts of an application take now.
#[derive(Default, Clone, Copy)]
struct Active {
    tasks: usize,
    spent_ms: u64,
}

fn invalid(error: impl std::fmt::Display) -> Refused {
    (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
}

fn today() -> u64 {
    millis(SystemTime::now()) / DAY_MS
}

/// The parts of a task and of a stage that the rules of an application limit.
struct Asked<'a> {
    outside: bool,
    timeout_secs: u64,
    cpu_millis: &'a mut u64,
    memory_mb: &'a mut u64,
    cache: &'a mut Option<String>,
}

impl Application {
    fn spent(&self, active: Active) -> u64 {
        let ended = if self.day == today() { self.spent_ms } else { 0 };

        ended + active.spent_ms
    }

    /// Why no task of the application starts now.
    fn held(&self, active: Active) -> Option<String> {
        if let Some(most) = self.rules.max_tasks.filter(|most| active.tasks >= *most) {
            return Some(format!("its application runs at most {most} tasks at once"));
        }

        self.spent_out(active).then(|| "its application used its CPU time of today, which starts again at midnight UTC".into())
    }

    fn spent_out(&self, active: Active) -> bool {
        self.rules.daily_cpu_secs.is_some_and(|secs| self.spent(active) >= secs * 1000)
    }
}

impl Signatory {
    /// Refuses what the rules forbid. A task that does not say what it needs gets no more than the rules give.
    fn admit(&self, asked: Asked) -> Result<(), Refused> {
        let name = &self.name;

        let above = |what: &str, most: String| {
            (StatusCode::UNPROCESSABLE_ENTITY, format!("the application {name} may use {what} {most}"))
        };

        if asked.outside && self.rules.containers_only {
            let reason = format!("the application {name} runs commands only in a container: name an image");

            return Err((StatusCode::FORBIDDEN, reason));
        }

        if let Some(most) = self.rules.max_secs.filter(|most| asked.timeout_secs > *most) {
            return Err(above("a time limit of at most", format!("{most} seconds")));
        }

        if let Some(most) = self.rules.max_cpu_millis {
            if *asked.cpu_millis > most {
                return Err(above("at most", format!("{} CPUs in a task", most as f64 / 1000.0)));
            }

            if *asked.cpu_millis == 0 {
                *asked.cpu_millis = most;
            }
        }

        if let Some(most) = self.rules.max_memory_mb {
            if *asked.memory_mb > most {
                return Err(above("at most", format!("{most} MB in a task")));
            }

            if *asked.memory_mb == 0 {
                *asked.memory_mb = most;
            }
        }

        if let Some(cache) = asked.cache {
            *cache = format!("{name}.{cache}");
        }

        Ok(())
    }

    /// Applies the rules to a task.
    pub fn sign_task(&self, spec: &mut NewTask) -> Result<(), Refused> {
        if !plain(&spec.job_id) {
            return Err(refused(BAD_JOB));
        }

        self.admit(task_asks(spec))
    }

    /// Names who sends a workflow and applies the rules to each of its stages.
    pub fn sign(&self, spec: &mut NewWorkflow) -> Result<(), Refused> {
        spec.application = Some(self.name.clone());

        for stage in &mut spec.stages {
            let label = stage.name.clone();

            self.admit(stage_asks(stage)).map_err(|(status, reason)| (status, format!("stage {label}: {reason}")))?;
        }

        Ok(())
    }
}

fn stage_asks(stage: &mut NewStage) -> Asked<'_> {
    Asked {
        outside: stage.image.is_none(),
        timeout_secs: stage.timeout_secs,
        cpu_millis: &mut stage.cpu_millis,
        memory_mb: &mut stage.memory_mb,
        cache: &mut stage.cache,
    }
}

fn task_asks(spec: &mut NewTask) -> Asked<'_> {
    Asked {
        outside: spec.command.is_some() && spec.image.is_none(),
        timeout_secs: spec.limits.timeout_secs,
        cpu_millis: &mut spec.cpu_millis,
        memory_mb: &mut spec.limits.memory_mb,
        cache: &mut spec.cache,
    }
}

/// Whether an application may give the id to a job. Its paths need no encoding, and it is never the id of a stage.
fn plain(id: &str) -> bool {
    !id.starts_with("wf-") && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

impl Cluster {
    fn active(&self) -> HashMap<&str, Active> {
        let mut active: HashMap<&str, Active> = HashMap::new();

        for (_, task) in self.tasks.of(RUNNING) {
            let Some(name) = task.spec.application.as_deref() else {
                continue;
            };

            let held = active.entry(name).or_default();

            held.tasks += 1;
            held.spent_ms += task.spending_ms();
        }

        active
    }

    /// The applications whose tasks wait although a node could run them, and why.
    pub(crate) fn held(&self) -> BTreeMap<String, String> {
        if self.applications.is_empty() {
            return BTreeMap::new();
        }

        let active = self.active();

        self.applications
            .iter()
            .filter_map(|(name, application)| {
                let reason = application.held(active.get(name.as_str()).copied().unwrap_or_default())?;

                Some((name.clone(), reason))
            })
            .collect()
    }

    /// Adds what an attempt that ended used to the day of its application.
    pub(crate) fn charge(&mut self, name: &str, spent_ms: u64) {
        let Some(application) = self.applications.get_mut(name) else {
            return;
        };

        let day = today();

        if application.day != day {
            (application.day, application.spent_ms) = (day, 0);
        }

        application.spent_ms += spent_ms;
        self.record_application(name);
    }

    fn record_application(&self, name: &str) {
        let Some(application) = self.applications.get(name) else {
            return;
        };

        self.journal.record(|| Change::Application {
            cluster: self.id.clone(),
            name: name.to_string(),
            digest: application.digest.clone(),
            rules: serde_json::to_string(&application.rules).unwrap_or_default(),
            created: application.created,
            day: application.day,
            spent_ms: application.spent_ms,
        });
    }

    pub fn describe_application(&self, name: &str) -> Option<ApplicationInfo> {
        let application = self.applications.get(name)?;
        let active = self.active().get(name).copied().unwrap_or_default();

        Some(ApplicationInfo {
            name: name.to_string(),
            rules: application.rules.clone(),
            created_ms: millis(application.created),
            running: active.tasks,
            cpu_secs_today: application.spent(active) / 1000,
        })
    }

    pub fn describe_applications(&self) -> Vec<ApplicationInfo> {
        self.applications.keys().filter_map(|name| self.describe_application(name)).collect()
    }

    /// The application that sent a job, or nothing when the owner did or there is no such job.
    fn job_owner(&self, job: &str) -> Option<&str> {
        self.jobs.get(job).and_then(|stat| stat.application.as_deref())
    }

    pub fn owns_task(&self, application: &str, id: u64) -> bool {
        self.tasks.get(&id).is_some_and(|task| task.spec.application.as_deref() == Some(application))
    }

    pub fn owns_job(&self, application: &str, id: &str) -> bool {
        self.job_owner(id) == Some(application)
    }

    pub fn owns_workflow(&self, application: &str, id: &str) -> bool {
        self.workflows.get(id).is_some_and(|workflow| workflow.spec.application.as_deref() == Some(application))
    }
}

impl Store {
    /// The cluster and the name of the application that holds a key.
    pub fn application_of(&self, digest: &str) -> Option<(String, String)> {
        self.applications().get(digest).cloned()
    }

    /// Creates an application and its key, which nobody can read again.
    pub fn create_application(&mut self, id: &str, request: NewApplication) -> Result<CreatedApplication, Refused> {
        if !valid_name(&request.name) {
            return Err(refused(BAD_NAME));
        }

        request.rules.check().map_err(invalid)?;

        let key = cluster::create_key();
        let application = self.add_application(id, &request.name, digest(&key), request.rules).map_err(refused)?;

        Ok(CreatedApplication { key, application })
    }

    fn add_application(&mut self, id: &str, name: &str, digest: String, rules: Rules) -> Result<ApplicationInfo, Denied> {
        let cluster = self.open(id);

        if cluster.applications.keys().any(|known| known.eq_ignore_ascii_case(name)) {
            return Err(TAKEN);
        }

        if cluster.applications.len() >= MAX_APPLICATIONS {
            return Err(TOO_MANY);
        }

        let application = Application {
            digest: digest.clone(),
            rules,
            created: SystemTime::now(),
            day: today(),
            spent_ms: 0,
        };

        cluster.applications.insert(name.to_string(), application);
        cluster.record_application(name);

        let described = cluster.describe_application(name).ok_or(NO_APPLICATION);

        self.applications().insert(digest, (id.to_string(), name.to_string()));

        described
    }

    pub fn set_rules(&mut self, id: &str, name: &str, rules: Rules) -> Result<ApplicationInfo, Refused> {
        rules.check().map_err(invalid)?;

        let missing = || refused(NO_APPLICATION);
        let cluster = self.get_mut(id).ok_or_else(missing)?;

        cluster.applications.get_mut(name).ok_or_else(missing)?.rules = rules;
        cluster.record_application(name);
        cluster.offer();

        cluster.describe_application(name).ok_or_else(missing)
    }

    /// Ends the key of an application and stops its open work. The history keeps its name.
    pub fn revoke_application(&mut self, id: &str, name: &str) -> Result<(), Denied> {
        let cluster = self.get_mut(id).ok_or(NO_APPLICATION)?;

        let revoked = cluster.applications.remove(name).ok_or(NO_APPLICATION)?;

        cluster.journal.record(|| Change::DropApplication {
            cluster: id.to_string(),
            name: name.to_string(),
        });

        let workflows: Vec<String> = cluster
            .workflows
            .of(OPEN)
            .filter(|(workflow, _)| cluster.owns_workflow(name, workflow))
            .map(|(workflow, _)| workflow.clone())
            .collect();

        self.applications().remove(&revoked.digest);

        for workflow in workflows {
            self.cancel_workflow(id, &workflow)?;
        }

        let cluster = self.get_mut(id).ok_or(NO_APPLICATION)?;
        let jobs: Vec<String> = cluster.jobs.of(name).map(str::to_string).collect();
        let cancelled: Vec<u64> = jobs.iter().flat_map(|job| cluster.end_job(job)).collect();

        cluster.journal.record(|| Change::Together(cancelled.iter().filter_map(|task| cluster.task_change(*task)).collect()));
        cluster.recount();
        self.advance(id);

        Ok(())
    }

    pub fn restore_application(&mut self, id: &str, name: String, application: Application) {
        self.applications().insert(application.digest.clone(), (id.to_string(), name.clone()));
        self.open(id).applications.insert(name, application);
    }

    pub(crate) fn application(&self, id: &str, name: &str) -> Result<&Application, Refused> {
        let cluster = self.get(id).ok_or_else(|| refused(NO_APPLICATION))?;
        let application = cluster.applications.get(name).ok_or_else(|| refused(NO_APPLICATION))?;

        if application.spent_out(cluster.active().get(name).copied().unwrap_or_default()) {
            let reason = format!("the application {name} used its CPU time of today, which starts again at midnight UTC");

            return Err((StatusCode::TOO_MANY_REQUESTS, reason));
        }

        Ok(application)
    }

    /// Names who sends tasks of one job and applies the rules of an application to them.
    pub fn sign_tasks(&self, id: &str, sender: Option<&str>, specs: &mut [NewTask]) -> Result<(), Refused> {
        let signatory = self.signatory(id, sender)?;

        for spec in specs {
            spec.application = sender.map(str::to_string);

            if self
                .get(id)
                .is_some_and(|cluster| cluster.jobs.contains(&spec.job_id) && cluster.job_owner(&spec.job_id) != sender)
            {
                return Err(refused(NOT_YOURS));
            }

            if let Some(signatory) = &signatory {
                signatory.sign_task(spec)?;
            }
        }

        Ok(())
    }

    /// The application that sends work, or nothing for the owner.
    pub fn signatory(&self, id: &str, sender: Option<&str>) -> Result<Option<Signatory>, Refused> {
        let Some(name) = sender else {
            return Ok(None);
        };

        Ok(Some(Signatory {
            name: name.to_string(),
            rules: self.application(id, name)?.rules.clone(),
        }))
    }
}

/// Milliseconds of one CPU that an attempt took. A task that reserves less than one CPU counts as one.
pub(crate) fn cost(since: Instant, cpu_millis: u64) -> u64 {
    since.elapsed().as_millis() as u64 * cpu_millis.max(1000) / 1000
}
