use super::Store;
use crate::journal::{Change, Item, Lost};
use crate::workflows::Workflow;

impl Store {
    /// Sends the present state of a row that the database refused.
    pub fn save_again(&self, (cluster, item): &Lost) {
        let Some(cluster) = self.get(cluster) else {
            return;
        };

        match item {
            Item::Task(id) => {
                let Some(task) = cluster.tasks.get(id) else {
                    return;
                };

                cluster.journal.record(|| {
                    Change::Together(cluster.new_task_change(*id).into_iter().chain(cluster.task_change(*id)).collect())
                });

                for (direction, files) in [("in", &task.inputs), ("out", &task.outputs)] {
                    for (name, bytes) in files {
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
                if let Some(module) = cluster.modules.get(sha) {
                    cluster.journal.record(|| Change::Module {
                        cluster: cluster.id.clone(),
                        sha: sha.clone(),
                        bytes: module.bytes.clone(),
                        used: module.used,
                    });
                }
            }
        }
    }
}
