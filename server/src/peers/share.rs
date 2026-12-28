use std::collections::{HashMap, HashSet};

use crate::part::Part;

/// The looks after which a part that nobody takes goes to any server.
const OVERDUE: u32 = 3;

/// How many parts each server has, as one of them sees it.
#[derive(Debug, Default)]
pub struct Share {
    pub mine: usize,
    pub others: Vec<usize>,
}

impl Share {
    /// The least that each server has when they are even, and the most.
    fn even(&self) -> (usize, usize) {
        let servers = self.others.len() + 1;

        (Part::COUNT / servers, Part::COUNT.div_ceil(servers))
    }

    fn poorer(&self) -> bool {
        self.others.iter().any(|count| *count < self.even().0)
    }

    /// Whether to give a part up.
    pub fn too_many(&self) -> bool {
        let (least, most) = self.even();

        self.mine > most || (self.mine > least && self.poorer())
    }

    /// How many parts to take.
    pub fn missing(&self) -> usize {
        let (least, most) = self.even();
        let wanted = if self.poorer() { least } else { most };

        wanted.saturating_sub(self.mine)
    }
}

/// The parts that nobody holds, with the times they were seen so.
#[derive(Default)]
pub struct Free(HashMap<Part, u32>);

impl Free {
    pub fn look(&mut self, held: &HashSet<Part>) {
        self.0.retain(|part, _| !held.contains(part));

        for part in Part::all().filter(|part| !held.contains(part)) {
            *self.0.entry(part).or_default() += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has_overdue(&self) -> bool {
        self.0.values().any(|looks| *looks > OVERDUE)
    }

    /// The parts to take: as many as are missing, and those that waited too long. Each server starts at a place of its own.
    pub fn choose(&self, missing: usize, start: usize) -> Vec<Part> {
        let parts: Vec<Part> = Part::all().collect();
        let turned = (0..parts.len()).map(|step| parts[(start + step) % parts.len()]);
        let free = turned.filter_map(|part| Some((part, *self.0.get(&part)?)));

        free.enumerate().filter(|(place, (_, looks))| *place < missing || *looks > OVERDUE).map(|(_, (part, _))| part).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lets servers give up and take parts in turns, and returns what each one has when nothing moves.
    fn settle(mut counts: Vec<usize>) -> Vec<usize> {
        for _ in 0..100 {
            let share = |counts: &[usize], me: usize| Share {
                mine: counts[me],
                others: counts.iter().enumerate().filter(|(other, _)| *other != me).map(|(_, count)| *count).collect(),
            };
            let before = counts.clone();

            for me in 0..counts.len() {
                if counts.iter().sum::<usize>() == Part::COUNT && share(&before, me).too_many() {
                    counts[me] -= 1;
                }
            }

            for me in 0..counts.len() {
                let free = Part::COUNT - counts.iter().sum::<usize>();

                counts[me] += share(&counts, me).missing().min(free);
            }

            if counts == before {
                return counts;
            }
        }

        panic!("the parts never settle: {counts:?}");
    }

    #[test]
    fn the_servers_share_all_the_parts_evenly() {
        for servers in 1..=20 {
            let mut first = vec![0; servers];

            first[0] = Part::COUNT;

            for start in [first, vec![0; servers]] {
                let counts = settle(start);
                let (least, most) = (counts.iter().min().unwrap(), counts.iter().max().unwrap());

                assert_eq!(counts.iter().sum::<usize>(), Part::COUNT, "{counts:?}");
                assert!(most - least <= 1, "{counts:?}");
            }
        }
    }

    #[test]
    fn a_part_that_nobody_takes_goes_to_any_server() {
        let mut free = Free::default();
        let one = Part::numbered(3).unwrap();
        let held: HashSet<Part> = Part::all().filter(|part| *part != one).collect();

        for _ in 0..OVERDUE {
            free.look(&held);

            assert!(free.choose(0, 0).is_empty());
            assert_eq!(free.choose(1, 9), [one]);
        }

        free.look(&held);

        assert!(free.has_overdue());
        assert_eq!(free.choose(0, 0), [one]);

        free.look(&Part::all().collect());

        assert!(free.is_empty() && free.choose(5, 0).is_empty());
    }
}
