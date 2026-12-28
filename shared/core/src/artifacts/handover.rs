use bytes::Bytes;
use http::StatusCode;
use sha2::{Digest, Sha256};
use synapse_protocol::project::{Project, ProjectFile};
use synapse_protocol::workflow::NewStage;

use crate::jobs::LOG_NAME;
use crate::limits::{refused, Refused};
use crate::state::{Cluster, Store};
use crate::workflows::{job, State, Workflow};

const FOLDER: &str = "needs";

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

            for (name, bytes) in task.outputs.iter().filter(|(name, _)| *name != LOG_NAME) {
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

    fn project(&self, sha: &str) -> Option<Project> {
        self.modules.get(sha).and_then(|module| serde_json::from_slice(&module.bytes).ok())
    }
}

impl Store {
    /// The project of a stage together with the files of the stages it reads, as a project of its own.
    pub fn hand_over(&mut self, id: &str, name: &str, workflow: &Workflow, stage: &NewStage) -> Result<Option<String>, Refused> {
        if stage.files_from.is_empty() {
            return Ok(stage.project.clone());
        }

        let cluster = self.open(id);

        let mut project = match &stage.project {
            Some(sha) => cluster.project(sha).ok_or_else(|| failed("the server no longer holds its project".into()))?,
            None => Project::default(),
        };

        let mut contents = Vec::new();

        for need in stage.files_from.iter().filter(|need| workflow.state(need) != State::Skipped) {
            for (file, bytes) in cluster.left_by(name, need)? {
                contents.push((file.sha.clone(), bytes));
                project.files.push(file);
            }
        }

        if project.files.is_empty() {
            return Ok(None);
        }

        project.files.sort_by(|one, other| one.path.cmp(&other.path));
        project.check().map_err(|error| failed(format!("the files of earlier stages do not fit: {error}")))?;

        let text = Bytes::from(serde_json::to_vec(&project).map_err(|error| failed(error.to_string()))?);
        let sha = digest(&text);

        contents.push((sha.clone(), text));

        self.put_files(id, contents).map_err(refused)?;
        self.require_project(id, &sha).map_err(refused)?;

        Ok(Some(sha))
    }
}
