use unicode_security::skeleton;

pub(crate) fn skeleton_of(name: &str) -> String {
    skeleton(&name.to_lowercase()).collect()
}
