use std::collections::HashSet;
use std::time::Duration;

use bytes::Bytes;
use http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::project::{Project, ProjectFile};
use synapse_protocol::workflow::NewStage;

use crate::jobs::LOG_NAME;
use crate::limits::{refused, Refused};
use crate::state::{Cluster, Store};
use crate::workflows::{job, Contents, State, Workflow};

const FOLDER: &str = "needs";
/// How long a client may take to send a project after it asked which files are missing.
const SENDING: Duration = Duration::from_secs(120);

fn failed(reason: String) -> Refused {
    (StatusCode::UNPROCESSABLE_ENTITY, reason)
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

impl Cluster {
    /// The files that a stage left, each under the name of the stage and the number of its shard.
    fn left_by(&self, workflow: &str, need: &str) -> Result<Vec<(ProjectFile, Bytes)>, Refused> {
        let gone = || failed(format!("the server no longer holds the files of {need}"));
        let stat = self.jobs.get(&job(workflow, need)).ok_or_else(gone)?;
        let mut files = Vec::new();

        for id in &stat.tasks {
            let task = self.tasks.get(id).ok_or_else(gone)?;
            let shard = task.spec.env.get("SYNAPSE_SHARD").map_or("1", String::as_str);

            for (name, content) in task.outputs.iter().filter(|(name, _)| *name != LOG_NAME) {
                let bytes = content.here().ok_or_else(gone)?;

                let file = ProjectFile {
                    path: format!("{FOLDER}/{need}/{shard}/{name}"),
                    sha: task.digest_of(name).cloned().unwrap_or_else(|| digest(bytes)),
                    size: bytes.len() as u64,
                    executable: false,
                };

                files.push((file, bytes.clone()));
            }
        }

        Ok(files)
    }

    /// Deletes the copies of files that only moved between the stages of a workflow that ended. While a client asks which
    /// files it must send they stay, because the answer may name one of them.
    pub(crate) fn drop_copies(&mut self, name: &str) {
        let Some(workflow) = self.workflows.get(name).filter(|workflow| workflow.finished()) else {
            return;
        };

        if self.asked.is_some_and(|asked| asked.elapsed() < SENDING) {
            return;
        }

        let readers = workflow.spec.stages.iter().filter(|stage| !stage.files_from.is_empty());

        let projects: HashSet<&str> = readers
            .filter_map(|stage| self.jobs.get(&job(name, &stage.name)))
            .flat_map(|stat| &stat.tasks)
            .filter_map(|id| self.tasks.get(id)?.spec.project.as_deref())
            .collect();

        if projects.is_empty() {
            return;
        }

        let needed = self.needed_files();
        let mut gone = HashSet::new();

        for sha in projects.into_iter().filter(|sha| !needed.contains(sha)) {
            let Some(project) = self.project(sha) else {
                continue;
            };

            let moved = project.files.into_iter().filter(|file| file.path.split('/').next() == Some(FOLDER));

            gone.extend(moved.map(|file| file.sha).filter(|sha| !needed.contains(sha.as_str())));
            gone.insert(sha.to_string());
        }

        self.drop_modules(gone);
    }

    fn project(&self, sha: &str) -> Option<Project> {
        self.modules.get(sha).and_then(|module| serde_json::from_slice(module.content.here()?).ok())
    }

    /// The files a stage takes from the stages before it, and last the project that names them. Empty when there are none.
    fn prepare(&self, name: &str, workflow: &Workflow, stage: &NewStage) -> Result<Vec<(String, Bytes)>, Refused> {
        let mut project = match &stage.project {
            Some(sha) => self.project(sha).ok_or_else(|| failed("the server no longer holds its project".into()))?,
            None => Project::default(),
        };

        let mut contents = Vec::new();

        for need in stage.files_from.iter().filter(|need| workflow.state(need) != State::Skipped) {
            for (file, bytes) in self.left_by(name, need)? {
                contents.push((file.sha.clone(), bytes));
                project.files.push(file);
            }
        }

        if project.files.is_empty() {
            return Ok(contents);
        }

        project.files.sort_by(|one, other| one.path.cmp(&other.path));
        project.check().map_err(|error| failed(format!("the files of earlier stages do not fit: {error}")))?;

        let text = Bytes::from(serde_json::to_vec(&project).map_err(|error| failed(error.to_string()))?);

        contents.push((digest(&text), text));

        Ok(contents)
    }
}

impl Store {
    /// The project of a stage together with the files of the stages it reads, as a project of its own. It is prepared once, however
    /// long the stage waits for room.
    pub fn hand_over(
        &mut self,
        id: &str,
        name: &str,
        workflow: &mut Workflow,
        stage: &NewStage,
    ) -> Result<Option<String>, Refused> {
        if stage.files_from.is_empty() {
            return Ok(stage.project.clone());
        }

        let contents = match workflow.prepared(&stage.name) {
            Some(contents) => contents,
            None => {
                let contents: Contents = self.open(id).prepare(name, workflow, stage)?.into();

                workflow.prepare(&stage.name, contents.clone());

                contents
            }
        };

        let Some((sha, _)) = contents.last() else {
            return Ok(None);
        };

        if self.require_project(id, sha).is_err() {
            self.put_files(id, contents.to_vec()).map_err(refused)?;
            self.require_project(id, sha).map_err(refused)?;
        }

        Ok(Some(sha.clone()))
    }
}
