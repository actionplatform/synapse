use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

const GROUPS: usize = 4;
const LANES: usize = 3;

pub trait Weighed {
    type Moment: Ord + Copy;
    type Kind: Ord + Copy;

    fn weight(&self) -> u64;

    /// The set this belongs to now, below `GROUPS`, or nothing when nobody looks for it by state.
    fn group(&self) -> Option<usize> {
        None
    }

    /// The lane where this waits for its age, below `LANES`, and the moment its age counts from.
    fn aging(&self) -> Option<(usize, Self::Moment)> {
        None
    }

    /// What this has in common with the others that are looked at together.
    fn kind(&self) -> Option<Self::Kind> {
        None
    }
}

struct Mark<M, C> {
    weight: u64,
    group: Option<usize>,
    aging: Option<(usize, M)>,
    kind: Option<C>,
}

/// Things with their total weight, their groups, their ages and their kinds. Every way to change one marks it, and only the marked
/// ones are weighed again.
pub struct Kept<K, V: Weighed> {
    items: BTreeMap<K, V>,
    marks: BTreeMap<K, Mark<V::Moment, V::Kind>>,
    groups: [BTreeSet<K>; GROUPS],
    lanes: [BTreeSet<(V::Moment, K)>; LANES],
    kinds: BTreeMap<V::Kind, BTreeSet<K>>,
    touched: BTreeSet<K>,
    total: u64,
}

impl<K, V: Weighed> Default for Kept<K, V> {
    fn default() -> Self {
        Self {
            items: BTreeMap::new(),
            marks: BTreeMap::new(),
            groups: std::array::from_fn(|_| BTreeSet::new()),
            lanes: std::array::from_fn(|_| BTreeSet::new()),
            kinds: BTreeMap::new(),
            touched: BTreeSet::new(),
            total: 0,
        }
    }
}

impl<K, V: Weighed> Deref for Kept<K, V> {
    type Target = BTreeMap<K, V>;

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl<K: Ord + Clone, V: Weighed> Kept<K, V> {
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ToOwned<Owned = K> + ?Sized,
    {
        let item = self.items.get_mut(key)?;

        self.touched.insert(key.to_owned());

        Some(item)
    }

    pub fn insert(&mut self, key: K, item: V) {
        self.touched.insert(key.clone());
        self.items.insert(key, item);
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ToOwned<Owned = K> + ?Sized,
    {
        let item = self.items.remove(key)?;

        self.touched.insert(key.to_owned());

        Some(item)
    }

    /// The things in a group now, in the order of their keys.
    pub fn of(&self, group: usize) -> impl Iterator<Item = (&K, &V)> {
        self.groups[group]
            .union(&self.touched)
            .filter_map(move |key| self.items.get_key_value(key))
            .filter(move |(_, item)| item.group() == Some(group))
    }

    /// The things of a lane as they were when they were last settled, the oldest first.
    pub fn oldest(&self, lane: usize) -> impl Iterator<Item = (V::Moment, &K)> {
        self.lanes[lane].iter().map(|(moment, key)| (*moment, key))
    }

    /// The keys of each kind as they were when they were last settled, in the order of the kinds.
    pub fn kinds(&self) -> impl Iterator<Item = (&V::Kind, &BTreeSet<K>)> {
        self.kinds.iter()
    }

    /// Weighs again what changed since the last time.
    pub fn settle(&mut self) {
        for key in std::mem::take(&mut self.touched) {
            if let Some(mark) = self.marks.remove(&key) {
                self.total -= mark.weight;

                if let Some(group) = mark.group {
                    self.groups[group].remove(&key);
                }

                if let Some((lane, moment)) = mark.aging {
                    self.lanes[lane].remove(&(moment, key.clone()));
                }

                if let Some(kind) = mark.kind {
                    self.leave_kind(kind, &key);
                }
            }

            let Some(item) = self.items.get(&key) else {
                continue;
            };

            let mark = Mark {
                weight: item.weight(),
                group: item.group(),
                aging: item.aging(),
                kind: item.kind(),
            };

            self.total += mark.weight;

            if let Some(group) = mark.group {
                self.groups[group].insert(key.clone());
            }

            if let Some((lane, moment)) = mark.aging {
                self.lanes[lane].insert((moment, key.clone()));
            }

            if let Some(kind) = mark.kind {
                self.kinds.entry(kind).or_default().insert(key.clone());
            }

            self.marks.insert(key, mark);
        }

        debug_assert!(self.exact(), "the totals differ from what is kept");
    }

    fn leave_kind(&mut self, kind: V::Kind, key: &K) {
        let Some(keys) = self.kinds.get_mut(&kind) else {
            return;
        };

        keys.remove(key);

        if keys.is_empty() {
            self.kinds.remove(&kind);
        }
    }

    pub fn total(&mut self) -> u64 {
        self.settle();

        self.total
    }

    fn exact(&self) -> bool {
        let walked = |group| self.items.iter().filter(move |(_, item)| item.group() == Some(group)).map(|(key, _)| key);

        self.total == self.items.values().map(V::weight).sum::<u64>()
            && self.groups.iter().enumerate().all(|(group, keys)| keys.iter().eq(walked(group)))
            && self.items.values().filter_map(V::aging).count() == self.lanes.iter().map(BTreeSet::len).sum::<usize>()
            && self.items.values().filter_map(V::kind).count() == self.kinds.values().map(BTreeSet::len).sum::<usize>()
            && self.lanes.iter().enumerate().all(|(lane, keys)| {
                keys.iter().all(|(moment, key)| self.items.get(key).and_then(V::aging) == Some((lane, *moment)))
            })
            && self.kinds.iter().all(|(kind, keys)| keys.iter().all(|key| self.items.get(key).and_then(V::kind) == Some(*kind)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Item(u64, Option<usize>);

    impl Weighed for Item {
        type Moment = u64;
        type Kind = u64;

        fn weight(&self) -> u64 {
            self.0
        }

        fn group(&self) -> Option<usize> {
            self.1
        }

        fn aging(&self) -> Option<(usize, u64)> {
            self.1.map(|group| (group, self.0))
        }

        fn kind(&self) -> Option<u64> {
            self.1.map(|_| self.0)
        }
    }

    fn keys(kept: &Kept<u64, Item>, group: usize) -> Vec<u64> {
        kept.of(group).map(|(key, _)| *key).collect()
    }

    #[test]
    fn a_change_shows_in_its_group_at_once_and_in_the_total_when_it_is_asked() {
        let mut kept = Kept::default();

        for key in [3, 1, 2] {
            kept.insert(key, Item(10, Some(0)));
        }

        assert_eq!(kept.total(), 30);

        *kept.get_mut(&1).unwrap() = Item(5, Some(1));
        kept.insert(4, Item(1, Some(0)));

        assert_eq!((keys(&kept, 0), keys(&kept, 1)), (vec![2, 3, 4], vec![1]));
        assert_eq!(kept.total(), 26);
        assert_eq!((keys(&kept, 0), keys(&kept, 1)), (vec![2, 3, 4], vec![1]));
    }

    #[test]
    fn what_is_replaced_or_removed_stops_counting() {
        let mut kept = Kept::default();

        for key in 0..4 {
            kept.insert(key, Item(10, Some(2)));
        }

        kept.settle();
        kept.insert(0, Item(1, None));

        assert!(kept.remove(&1).is_some());
        assert!(kept.remove(&2).is_some());
        assert!(kept.remove(&2).is_none());
        assert!(kept.get_mut(&2).is_none());
        assert_eq!(keys(&kept, 2), [3]);
        assert_eq!(kept.total(), 11);

        kept.insert(2, Item(7, Some(2)));

        assert_eq!(kept.total(), 18);
        assert_eq!(keys(&kept, 2), [2, 3]);
    }

    #[test]
    fn the_oldest_comes_first_and_equal_ones_are_together() {
        let mut kept = Kept::default();

        for (key, age) in [(1, 30), (2, 10), (3, 30), (4, 20)] {
            kept.insert(key, Item(age, Some(0)));
        }

        kept.settle();

        assert_eq!(kept.oldest(0).collect::<Vec<_>>(), [(10, &2), (20, &4), (30, &1), (30, &3)]);
        assert_eq!(kept.kinds().map(|(_, keys)| keys.len()).collect::<Vec<_>>(), [1, 1, 2]);

        kept.get_mut(&2).unwrap().0 = 30;
        kept.remove(&4);
        kept.settle();

        assert_eq!(kept.oldest(0).map(|(_, key)| *key).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(kept.kinds().map(|(_, keys)| keys.len()).collect::<Vec<_>>(), [3]);
    }
}
