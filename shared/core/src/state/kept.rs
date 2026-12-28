use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

const GROUPS: usize = 3;

pub trait Weighed {
    fn weight(&self) -> u64;

    /// The set this belongs to now, below `GROUPS`, or nothing when nobody looks for it by state.
    fn group(&self) -> Option<usize> {
        None
    }
}

struct Mark {
    weight: u64,
    group: Option<usize>,
}

/// Things of one kind with their total weight and their groups. Every way to change one marks it, and only the marked
/// ones are weighed again.
pub struct Kept<K, V> {
    items: BTreeMap<K, V>,
    marks: BTreeMap<K, Mark>,
    groups: [BTreeSet<K>; GROUPS],
    touched: BTreeSet<K>,
    total: u64,
}

impl<K, V> Default for Kept<K, V> {
    fn default() -> Self {
        Self {
            items: BTreeMap::new(),
            marks: BTreeMap::new(),
            groups: std::array::from_fn(|_| BTreeSet::new()),
            touched: BTreeSet::new(),
            total: 0,
        }
    }
}

impl<K, V> Deref for Kept<K, V> {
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

    pub fn retain(&mut self, keep: impl Fn(&K, &V) -> bool) {
        let touched = &mut self.touched;

        self.items.retain(|key, item| {
            let kept = keep(key, item);

            if !kept {
                touched.insert(key.clone());
            }

            kept
        });
    }

    /// The things in a group now, in the order of their keys.
    pub fn of(&self, group: usize) -> impl Iterator<Item = (&K, &V)> {
        self.groups[group]
            .union(&self.touched)
            .filter_map(move |key| self.items.get_key_value(key))
            .filter(move |(_, item)| item.group() == Some(group))
    }

    /// Weighs again what changed since the last time.
    pub fn settle(&mut self) {
        for key in std::mem::take(&mut self.touched) {
            if let Some(mark) = self.marks.remove(&key) {
                self.total -= mark.weight;

                if let Some(group) = mark.group {
                    self.groups[group].remove(&key);
                }
            }

            let Some(item) = self.items.get(&key) else {
                continue;
            };

            let mark = Mark {
                weight: item.weight(),
                group: item.group(),
            };

            self.total += mark.weight;

            if let Some(group) = mark.group {
                self.groups[group].insert(key.clone());
            }

            self.marks.insert(key, mark);
        }

        debug_assert!(self.exact(), "the totals differ from what is kept");
    }

    pub fn total(&mut self) -> u64 {
        self.settle();

        self.total
    }

    fn exact(&self) -> bool {
        let walked = |group| self.items.iter().filter(move |(_, item)| item.group() == Some(group)).map(|(key, _)| key);

        self.total == self.items.values().map(V::weight).sum::<u64>()
            && self.groups.iter().enumerate().all(|(group, keys)| keys.iter().eq(walked(group)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Item(u64, Option<usize>);

    impl Weighed for Item {
        fn weight(&self) -> u64 {
            self.0
        }

        fn group(&self) -> Option<usize> {
            self.1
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
        kept.retain(|key, _| *key != 1);

        assert!(kept.remove(&2).is_some());
        assert!(kept.remove(&2).is_none());
        assert!(kept.get_mut(&2).is_none());
        assert_eq!(keys(&kept, 2), [3]);
        assert_eq!(kept.total(), 11);

        kept.insert(2, Item(7, Some(2)));

        assert_eq!(kept.total(), 18);
        assert_eq!(keys(&kept, 2), [2, 3]);
    }
}
