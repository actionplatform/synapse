use std::collections::BTreeMap;
use std::ops::Index;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

type Map = BTreeMap<String, String>;

/// The variables of a task. The tasks of a stage share those that are the same for all of them.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    shared: Arc<Map>,
    own: Map,
}

impl Variables {
    pub fn sharing(shared: Arc<Map>) -> Self {
        Self {
            shared,
            own: Map::new(),
        }
    }

    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.own.insert(name.into(), value.into());
    }

    pub fn get(&self, name: &str) -> Option<&String> {
        self.own.get(name).or_else(|| self.shared.get(name))
    }

    pub fn len(&self) -> usize {
        self.own.len() + self.shared.keys().filter(|name| !self.own.contains_key(*name)).count()
    }

    pub fn is_empty(&self) -> bool {
        self.own.is_empty() && self.shared.is_empty()
    }

    /// All of them as one map, for the machine that runs the task.
    pub fn joined(self) -> Map {
        let mut joined = Arc::unwrap_or_clone(self.shared);

        joined.extend(self.own);

        joined
    }
}

impl From<Map> for Variables {
    fn from(own: Map) -> Self {
        Self {
            shared: Arc::default(),
            own,
        }
    }
}

impl Index<&str> for Variables {
    type Output = String;

    fn index(&self, name: &str) -> &String {
        self.get(name).expect("a variable of the task")
    }
}

impl Serialize for Variables {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut joined: BTreeMap<&String, &String> = self.shared.iter().collect();

        joined.extend(&self.own);
        joined.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Variables {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Map::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> Map {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn shared_variables_read_and_travel_as_one_map() {
        let shared = Arc::new(map(&[("A", "1"), ("SHARD", "none")]));
        let mut variables = Variables::sharing(shared.clone());

        variables.insert("SHARD", "2");
        variables.insert("B", "3");

        let joined = map(&[("A", "1"), ("B", "3"), ("SHARD", "2")]);
        let text = serde_json::to_string(&variables).unwrap();

        assert_eq!((variables.len(), variables["SHARD"].as_str(), variables.get("C")), (3, "2", None));
        assert_eq!(text, serde_json::to_string(&joined).unwrap());
        assert_eq!(serde_json::from_str::<Variables>(&text).unwrap().joined(), joined);
        assert_eq!(variables.joined(), joined);
        assert_eq!(shared["SHARD"], "none");
    }
}
