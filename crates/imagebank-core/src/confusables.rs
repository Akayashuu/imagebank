use unicode_security::skeleton;

pub(crate) fn clash<'a>(existing: impl IntoIterator<Item = &'a str>, name: &str) -> Option<&'a str> {
    let key = skeleton_of(name);
    existing
        .into_iter()
        .find(|other| *other != name && skeleton_of(other) == key)
}

fn skeleton_of(name: &str) -> String {
    skeleton(&name.to_lowercase()).collect()
}
