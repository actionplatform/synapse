use synapse_protocol::NodeLabels;

/// The labels of the node: those it was given, its system, and `docker` while an engine answers.
pub fn labels(given: &[String], docker: bool) -> Vec<String> {
    let mut labels = given.to_vec();
    labels.push(std::env::consts::OS.into());

    if docker {
        labels.push("docker".into());
    }

    labels.sort();
    labels.dedup();

    labels
}

/// What the machine has now, and what the server was last told.
#[derive(Default)]
pub struct Labels {
    current: NodeLabels,
    told: Option<NodeLabels>,
}

impl Labels {
    pub fn new(current: NodeLabels) -> Self {
        Self {
            current,
            told: None,
        }
    }

    /// What to register with.
    pub fn register(&self) -> NodeLabels {
        self.current.clone()
    }

    pub fn told(&mut self, labels: NodeLabels) {
        self.told = Some(labels);
    }

    /// Keeps what the machine has now, and answers it when the server does not know it.
    pub fn changed(&mut self, current: NodeLabels) -> Option<NodeLabels> {
        self.current = current;

        (self.told.as_ref() != Some(&self.current)).then(|| self.current.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(docker: bool) -> NodeLabels {
        NodeLabels {
            labels: labels(&[], docker),
            ..NodeLabels::default()
        }
    }

    #[test]
    fn docker_is_a_label_only_while_its_engine_answers() {
        let given = vec!["desktop".to_string(), "desktop".to_string()];
        let mut without = vec!["desktop".to_string(), std::env::consts::OS.to_string()];

        without.sort();

        assert_eq!(labels(&given, false), without);
        assert!(labels(&given, true).contains(&"docker".to_string()));
        assert_eq!(labels(&given, true).len(), 3);
    }

    #[test]
    fn the_server_is_told_each_change_until_it_answers() {
        let mut kept = Labels::new(found(false));

        kept.told(kept.register());

        assert_eq!(kept.changed(found(false)), None);
        assert_eq!(kept.changed(found(true)), Some(found(true)));
        assert_eq!(kept.changed(found(true)), Some(found(true)));
        assert_eq!(kept.register(), found(true));

        kept.told(found(true));

        assert_eq!(kept.changed(found(true)), None);
        assert_eq!(kept.changed(found(false)), Some(found(false)));
    }
}
