use serde_json::{Map, Value};

use super::holds_objects;
use crate::import::secrets::is_allowed_key;

pub(super) const MAX_JOB_DEPTH: usize = 16;

#[derive(Debug)]
pub(super) enum Step {
    Key { key: String, position: usize },
    Position(usize),
}

#[derive(Debug)]
pub(super) struct Node {
    parent: Option<usize>,
    step: Step,
}

#[derive(Debug, Default)]
pub(super) struct Locations {
    pub(super) nodes: Vec<Node>,
    pub(super) jobs: Vec<usize>,
    pub(super) cuts: Vec<usize>,
}

impl Locations {
    pub(super) fn collect(document: &Value) -> Self {
        let mut locations = Self::default();
        if let Value::Object(root) = document {
            for (position, (key, value)) in root.iter().enumerate() {
                locations.visit(
                    value,
                    None,
                    Step::Key {
                        key: key.clone(),
                        position,
                    },
                    1,
                );
            }
        }
        locations
    }

    fn visit(&mut self, value: &Value, parent: Option<usize>, step: Step, level: usize) {
        match value {
            Value::Object(_) | Value::Array(_) if level > MAX_JOB_DEPTH => {
                if matches!(value, Value::Object(_)) || holds_objects(value) {
                    let node = self.push(parent, step);
                    self.cuts.push(node);
                }
            }
            Value::Object(object) => {
                let node = self.push(parent, step);
                self.jobs.push(node);
                for (position, (key, nested)) in object.iter().enumerate() {
                    let key_step = Step::Key {
                        key: key.clone(),
                        position,
                    };
                    self.visit(nested, Some(node), key_step, level.saturating_add(1));
                }
            }
            Value::Array(items) => {
                let node = self.push(parent, step);
                for (position, item) in items.iter().enumerate() {
                    self.visit(
                        item,
                        Some(node),
                        Step::Position(position),
                        level.saturating_add(1),
                    );
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn push(&mut self, parent: Option<usize>, step: Step) -> usize {
        self.nodes.push(Node { parent, step });
        self.nodes.len().saturating_sub(1)
    }

    fn chain(&self, node: usize) -> Vec<&Step> {
        let mut steps = Vec::new();
        let mut current = Some(node);
        while let Some(found) = current.and_then(|id| self.nodes.get(id)) {
            steps.push(&found.step);
            current = found.parent;
        }
        steps.reverse();
        steps
    }

    #[cfg(test)]
    pub(super) fn key_bytes(&self) -> usize {
        self.nodes
            .iter()
            .map(|node| match &node.step {
                Step::Key { key, .. } => key.len(),
                Step::Position(_) => 0,
            })
            .sum()
    }

    pub(super) fn pointer(&self, node: usize) -> String {
        self.chain(node)
            .into_iter()
            .map(|step| match step {
                Step::Key { key, .. } if is_allowed_key(key) => format!("/{}", escape_key(key)),
                Step::Key { position, .. } => format!("/#{position}"),
                Step::Position(position) => format!("/{position}"),
            })
            .collect()
    }

    pub(super) fn value_at<'a>(&self, document: &'a Value, node: usize) -> Option<&'a Value> {
        self.chain(node)
            .into_iter()
            .try_fold(document, |value, step| match (value, step) {
                (Value::Object(object), Step::Key { key, .. }) => object.get(key),
                (Value::Array(items), Step::Position(position)) => items.get(*position),
                _ => None,
            })
    }

    pub(super) fn job<'a>(&self, document: &'a Value, position: usize) -> Option<&'a Map<String, Value>> {
        let node = *self.jobs.get(position)?;
        self.value_at(document, node)?.as_object()
    }
}

fn escape_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}
