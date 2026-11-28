pub(super) const SCHEMELESS_USERINFO: &str = concat!(
    r"(?P<lead>^|[^A-Za-z0-9._%+:/@\[-]|[^/]/)",
    r"(?P<user>[A-Za-z0-9._%+-]+):(?:[^\s/]|/[^\s/])\S*",
    r"(?P<tail>@(?:",
    r"\[[0-9A-Fa-f:.]+\]",
    r"|(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b",
    r"|(?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z][A-Za-z0-9-]*[A-Za-z0-9]\b",
    r"|(?i:localhost)\b",
    r"|[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?:[0-9]{1,5}\b",
    r"))",
);

pub(super) const SCHEMELESS_USERINFO_REPLACEMENT: &str = "${lead}${user}:[redacted]";

const ADDRESS_LABELS: &[&str] = &[
    "author", "bcc", "cc", "contact", "email", "from", "im", "mail", "mailto", "replyto", "sender", "sip",
    "sips", "tel", "to", "xmpp",
];

pub(super) fn names_no_address_label(user_and_password: &str) -> bool {
    let label: String = user_and_password
        .split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .skip_while(|character| !is_user_character(*character))
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_lowercase())
        .collect();
    !ADDRESS_LABELS.contains(&label.as_str())
}

fn is_user_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '%' | '+' | '-')
}
