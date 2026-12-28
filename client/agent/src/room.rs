use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sysinfo::System;

/// The part of the memory, in percent, that stays free when a busy node takes one more task.
const SPARE_MEMORY: u64 = 15;
/// What a task whose needs are not known may take: this part of the memory, and never more than `MOST`.
const SHARE: u64 = 8;
const MOST: u64 = 1 << 30;
/// How long a command runs before the free memory of the machine shows what it uses.
const SETTLED: Duration = Duration::from_secs(30);

/// Free and total bytes.
type Memory = (u64, u64);

fn memory() -> Memory {
    let mut system = System::new();
    system.refresh_memory();

    (system.available_memory(), system.total_memory())
}

fn share(total: u64) -> u64 {
    (total / SHARE).min(MOST)
}

struct Claim {
    bytes: u64,
    /// Absent while the slot still waits for a task.
    until: Option<Instant>,
}

#[derive(Default)]
struct Claims {
    next: u64,
    held: BTreeMap<u64, Claim>,
}

impl Claims {
    /// Memory that will be used soon and still shows as free.
    fn expected(&self, now: Instant) -> u64 {
        self.held.values().filter(|claim| claim.until.is_none_or(|until| until > now)).map(|claim| claim.bytes).sum()
    }
}

/// Decides how many slots may ask for a task, so that tasks that start together do not take more than the free memory.
#[derive(Default)]
pub struct Room(Mutex<Claims>);

impl Room {
    fn claims(&self) -> MutexGuard<'_, Claims> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A place for one more task. A node that runs nothing always has one.
    pub fn enter(&self) -> Option<Place<'_>> {
        self.enter_with(memory())
    }

    fn enter_with(&self, (free, total): Memory) -> Option<Place<'_>> {
        let mut claims = self.claims();
        let bytes = share(total);
        let needed = (total / 100 * SPARE_MEMORY).saturating_add(claims.expected(Instant::now())).saturating_add(bytes);

        if !claims.held.is_empty() && free < needed {
            return None;
        }

        let id = claims.next;

        claims.next += 1;
        claims.held.insert(id, Claim { bytes, until: None });

        Some(Place { room: self, id })
    }
}

/// Held by a slot from the moment it asks for a task until the task ends.
pub struct Place<'a> {
    room: &'a Room,
    id: u64,
}

impl Place<'_> {
    /// Counts what the task will use. A module takes its memory at once, so the free memory already shows it.
    pub fn start(&self, command: bool, memory_mb: u64) {
        let mut claims = self.room.claims();

        let Some(claim) = claims.held.get_mut(&self.id) else {
            return;
        };

        claim.until = Some(Instant::now() + SETTLED);

        if !command {
            claim.bytes = 0;
        } else if memory_mb > 0 {
            claim.bytes = memory_mb.saturating_mul(1 << 20);
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.room.claims().held.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn fill(room: &Room, memory: Memory) -> Vec<Place<'_>> {
        std::iter::from_fn(|| room.enter_with(memory)).take(8).collect()
    }

    #[test]
    fn slots_that_ask_together_fit_in_the_free_memory() {
        let room = Room::default();

        assert_eq!(fill(&room, (7 * GB, 8 * GB)).len(), 5);
        assert_eq!(fill(&room, (60 * GB, 64 * GB)).len(), 8);
    }

    #[test]
    fn an_idle_node_always_takes_one_task() {
        let room = Room::default();
        let first = room.enter_with((0, 8 * GB));

        assert!(first.is_some());
        assert!(room.enter_with((0, 8 * GB)).is_none());

        drop(first);

        assert!(room.enter_with((0, 8 * GB)).is_some());
    }

    #[test]
    fn a_command_counts_until_its_use_shows() {
        let room = Room::default();
        let place = room.enter_with((7 * GB, 8 * GB)).unwrap();

        place.start(true, 5 * 1024);

        assert!(room.enter_with((7 * GB, 8 * GB)).is_none());

        room.claims().held.values_mut().for_each(|claim| claim.until = Some(Instant::now()));

        assert!(room.enter_with((7 * GB, 8 * GB)).is_some());
    }

    #[test]
    fn a_module_leaves_its_place_to_the_next_slot() {
        let room = Room::default();
        let place = room.enter_with((3 * GB, 8 * GB)).unwrap();

        assert!(room.enter_with((3 * GB, 8 * GB)).is_none());

        place.start(false, 512);

        assert!(room.enter_with((3 * GB, 8 * GB)).is_some());
    }
}
