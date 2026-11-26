use std::fmt;

pub(crate) struct Visible<'text>(pub(crate) &'text str);

impl fmt::Display for Visible<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|character| {
            if character.is_control() {
                write!(f, "\\u{{{:x}}}", u32::from(character))
            } else {
                write!(f, "{character}")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_are_written_as_escapes() {
        assert_eq!(Visible("a\u{1b}[2Jb\n").to_string(), "a\\u{1b}[2Jb\\u{a}");
    }

    #[test]
    fn printable_text_is_written_as_it_is() {
        assert_eq!(Visible("héllo, world").to_string(), "héllo, world");
    }
}
