use std::collections::BTreeSet;

use synapse_protocol::workflow::StageInfo;

/// The stages in the order of their needs.
pub fn needs_first(stages: &[StageInfo]) -> Vec<&StageInfo> {
    fn place<'a>(
        stage: &'a StageInfo,
        stages: &'a [StageInfo],
        placed: &mut BTreeSet<&'a str>,
        ordered: &mut Vec<&'a StageInfo>,
    ) {
        if !placed.insert(&stage.name) {
            return;
        }

        for need in stages.iter().filter(|other| stage.needs.contains(&other.name)) {
            place(need, stages, placed, ordered);
        }

        ordered.push(stage);
    }

    let mut placed = BTreeSet::new();
    let mut ordered = Vec::new();

    for stage in stages {
        place(stage, stages, &mut placed, &mut ordered);
    }

    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_comes_after_the_jobs_it_needs() {
        let stage = |name: &str, needs: &[&str]| StageInfo {
            name: name.into(),
            needs: needs.iter().map(|need| need.to_string()).collect(),
            label: None,
            summary: String::new(),
            runs_on: Vec::new(),
            image: None,
            shards: 1,
            state: "done".into(),
            reason: None,
            job_id: None,
            shards_done: 1,
            shards_failed: 0,
        };
        let stages =
            [stage("after", &["shard"]), stage("last", &["after", "shard"]), stage("shard", &["start"]), stage("start", &[])];
        let names: Vec<&str> = needs_first(&stages).iter().map(|stage| stage.name.as_str()).collect();

        assert_eq!(names, ["start", "shard", "after", "last"]);
    }
}
