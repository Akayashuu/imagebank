use std::collections::HashMap;

use unicode_security::skeleton;

pub(super) struct Skeletons {
    names: HashMap<String, String>,
}

impl Skeletons {
    pub(super) fn of<'a>(existing: impl IntoIterator<Item = &'a str>) -> Self {
        let mut skeletons = Self {
            names: HashMap::new(),
        };
        for name in existing {
            skeletons.insert(name);
        }
        skeletons
    }

    pub(super) fn clash(&self, name: &str) -> Option<&str> {
        self.names
            .get(&skeleton_of(name))
            .map(String::as_str)
            .filter(|other| *other != name)
    }

    pub(super) fn insert(&mut self, name: &str) {
        self.names
            .entry(skeleton_of(name))
            .or_insert_with(|| name.to_owned());
    }
}

fn skeleton_of(name: &str) -> String {
    skeleton(name).collect()
}
