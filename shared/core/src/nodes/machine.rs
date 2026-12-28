/// The least of a processor that a task gets, in thousandths.
const MIN_PACE: u64 = 10;

/// How many tasks a machine runs at once.
pub fn slots(requested: Option<usize>, cores: usize) -> usize {
    requested.unwrap_or(cores).max(1)
}

pub fn declared_memory(requested: Option<u64>, total: u64) -> u64 {
    requested.map_or(total, |requested| requested.min(total))
}

/// Splits the processors a node may use evenly between its tasks.
pub fn pace(limit: Option<u64>, running: usize) -> Option<u64> {
    limit.map(|millis| (millis / running.max(1) as u64).max(MIN_PACE))
}
