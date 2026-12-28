use anyhow::{bail, Result};
use synapse_protocol::JobInfo;

/// Whether every task of a job ended. It fails when the server no longer holds the tasks that were sent.
pub fn settled(job: &JobInfo, sent: usize) -> Result<bool> {
    if job.total != sent {
        bail!("the server holds {} of the {sent} tasks of {}", job.total, job.job_id);
    }

    Ok(job.done + job.failed == sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(total: usize, done: usize, failed: usize) -> JobInfo {
        JobInfo {
            job_id: "job".into(),
            total,
            staging: 0,
            pending: 0,
            running: total - done - failed,
            done,
            failed,
            tasks: Vec::new(),
        }
    }

    #[test]
    fn a_job_the_server_lost_is_not_a_success() {
        assert!(settled(&job(0, 0, 0), 3).is_err());
        assert!(settled(&job(2, 2, 0), 3).is_err());
        assert!(!settled(&job(3, 2, 0), 3).unwrap());
        assert!(settled(&job(3, 2, 1), 3).unwrap());
    }
}
