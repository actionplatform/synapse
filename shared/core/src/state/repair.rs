use super::Store;
use crate::journal::{Change, Item, Lost};
use crate::workflows::Workflow;

impl Store {
    /// Sends the present state of a row that the database refused.
    pub fn save_again(&mut self, (cluster, item): &Lost) {
        let Some(cluster) = self.get_mut(cluster) else {
            return;
        };

        match item {
            Item::Task(id) => {
                let Some(task) = cluster.tasks.get(id) else {
                    return;
                };

                cluster.jobs.unsaved(&task.spec.job_id);

                cluster.journal.record(|| {
                    Change::Together(cluster.new_task_change(*id).into_iter().chain(cluster.whole_task_change(*id)).collect())
                });

                for (direction, files) in [("in", &task.inputs), ("out", &task.outputs)] {
                    for (name, bytes) in files.iter().filter_map(|(name, content)| Some((name, content.here()?))) {
                        cluster.record_file(*id, direction, name, bytes);
                    }
                }
            }
            Item::Workflow(id) => cluster.journal.record(|| {
                Change::Together(
                    cluster.new_workflow_change(id, Workflow::text).into_iter().chain(cluster.workflow_change(id)).collect(),
                )
            }),
            Item::Module(sha) => {
                if let Some((module, bytes)) = cluster.modules.get(sha).and_then(|module| Some((module, module.content.here()?)))
                {
                    cluster.journal.record(|| Change::Module {
                        cluster: cluster.id.clone(),
                        sha: sha.clone(),
                        bytes: bytes.clone(),
                        used: module.used,
                    });
                }
            }
        }
    }
}
