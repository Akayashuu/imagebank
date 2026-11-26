use serde_json::{Map, Value};
use thiserror::Error;

use super::holds_objects;
use crate::import::secrets::is_allowed_key;

pub(super) const MAX_JOB_DEPTH: usize = 16;
pub(super) const MAX_LOCATION_NODES: usize = 1 << 20;
pub(super) const MAX_LOCATION_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(in crate::import) enum LocationBudget {
    #[error(
        "the manifest has more than {MAX_LOCATION_NODES} objects and arrays, the most the importer keeps locations for"
    )]
    Nodes,
    #[error(
        "the manifest has more than {MAX_LOCATION_BYTES} bytes of keys on its objects and arrays, the most the importer keeps locations for"
    )]
    Bytes,
}

#[derive(Debug)]
pub(super) enum Step {
    Key(String),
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
    key_bytes: usize,
}

impl Locations {
    pub(super) fn collect(document: &Value) -> Result<Self, LocationBudget> {
        let mut locations = Self::default();
        if let Value::Object(root) = document {
            for (key, value) in root {
                locations.visit(value, None, Step::Key(key.clone()), 1)?;
            }
        }
        Ok(locations)
    }

    fn visit(
        &mut self,
        value: &Value,
        parent: Option<usize>,
        step: Step,
        level: usize,
    ) -> Result<(), LocationBudget> {
        match value {
            Value::Object(_) | Value::Array(_) if level > MAX_JOB_DEPTH => {
                if matches!(value, Value::Object(_)) || holds_objects(value) {
                    let node = self.push(parent, step)?;
                    self.cuts.push(node);
                }
            }
            Value::Object(object) => {
                let node = self.push(parent, step)?;
                self.jobs.push(node);
                for (key, nested) in object {
                    self.visit(
                        nested,
                        Some(node),
                        Step::Key(key.clone()),
                        level.saturating_add(1),
                    )?;
                }
            }
            Value::Array(items) => {
                let node = self.push(parent, step)?;
                for (position, item) in items.iter().enumerate() {
                    self.visit(
                        item,
                        Some(node),
                        Step::Position(position),
                        level.saturating_add(1),
                    )?;
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
        Ok(())
    }

    fn push(&mut self, parent: Option<usize>, step: Step) -> Result<usize, LocationBudget> {
        if self.nodes.len() >= MAX_LOCATION_NODES {
            return Err(LocationBudget::Nodes);
        }
        if let Step::Key(key) = &step {
            self.key_bytes = self.key_bytes.saturating_add(key.len());
            if self.key_bytes > MAX_LOCATION_BYTES {
                return Err(LocationBudget::Bytes);
            }
        }
        self.nodes.push(Node { parent, step });
        Ok(self.nodes.len().saturating_sub(1))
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

    pub(super) fn pointer(&self, node: usize) -> String {
        self.chain(node)
            .into_iter()
            .map(|step| match step {
                Step::Key(key) if is_allowed_key(key) => format!("/{}", escape_key(key)),
                Step::Key(_) => "/?".to_owned(),
                Step::Position(position) => format!("/{position}"),
            })
            .collect()
    }

    pub(super) fn value_at<'a>(&self, document: &'a Value, node: usize) -> Option<&'a Value> {
        self.chain(node)
            .into_iter()
            .try_fold(document, |value, step| match (value, step) {
                (Value::Object(object), Step::Key(key)) => object.get(key),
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
