use std::fmt;

use serde::{Deserialize, Serialize};

const DAY_MINUTES: u16 = 24 * 60;
const MIN_CPU_MILLIS: u64 = 100;
const MAX_CPU_MILLIS: u64 = 1024 * 1000;
const MIN_MEMORY_MB: u64 = 16;

/// What the owner of the cluster lets the tasks of a node use. An absent value leaves it to the machine.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct NodeLimits {
    /// Thousandths of a core, for all the tasks of the node together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
}

/// The part of the day in which a node takes tasks, in minutes since midnight UTC. It may cross midnight.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Hours {
    pub from: u16,
    pub to: u16,
}

impl NodeLimits {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Why the limits make no sense.
    pub fn invalid(&self) -> Option<&'static str> {
        if self.cpu_millis.is_some_and(|millis| !(MIN_CPU_MILLIS..=MAX_CPU_MILLIS).contains(&millis)) {
            return Some("the CPU limit must be at least 0.1 cores");
        }

        if self.memory_mb.is_some_and(|memory_mb| memory_mb < MIN_MEMORY_MB) {
            return Some("the memory limit must be at least 16 MB");
        }

        if self.hours.is_some_and(|hours| hours.from == hours.to || hours.from.max(hours.to) >= DAY_MINUTES) {
            return Some("the hours must be two different times of the day");
        }

        None
    }

    /// Tasks that the CPU limit lets run at once.
    pub fn tasks(&self) -> usize {
        self.cpu_millis.map_or(usize::MAX, |millis| millis.div_ceil(1000) as usize)
    }
}

impl Hours {
    pub fn contain(&self, epoch_secs: u64) -> bool {
        let minute = (epoch_secs / 60 % u64::from(DAY_MINUTES)) as u16;

        if self.from < self.to {
            (self.from..self.to).contains(&minute)
        } else {
            minute >= self.from || minute < self.to
        }
    }
}

impl fmt::Display for Hours {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02} to {:02}:{:02} UTC", self.from / 60, self.from % 60, self.to / 60, self.to % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_may_cross_midnight() {
        let at = |hour: u64| 86_400 * 100 + hour * 3600;
        let day = Hours {
            from: 480,
            to: 1080,
        };
        let night = Hours {
            from: 1320,
            to: 360,
        };

        assert_eq!([7, 8, 17, 18].map(|hour| day.contain(at(hour))), [false, true, true, false]);
        assert_eq!([21, 22, 0, 5, 6].map(|hour| night.contain(at(hour))), [false, true, true, true, false]);
        assert_eq!(night.to_string(), "22:00 to 06:00 UTC");
    }

    #[test]
    fn senseless_limits_are_refused() {
        let hours = |from, to| NodeLimits {
            hours: Some(Hours { from, to }),
            ..NodeLimits::default()
        };
        let cpu = |millis| NodeLimits {
            cpu_millis: Some(millis),
            ..NodeLimits::default()
        };
        let memory = NodeLimits {
            memory_mb: Some(0),
            ..NodeLimits::default()
        };

        assert!(NodeLimits::default().invalid().is_none());
        assert!(hours(0, 1439).invalid().is_none());
        assert!(cpu(1500).invalid().is_none());

        for limits in [hours(60, 60), hours(0, 1440), cpu(0), cpu(u64::MAX), memory] {
            assert!(limits.invalid().is_some(), "{limits:?}");
        }

        assert_eq!(cpu(1500).tasks(), 2);
    }
}
