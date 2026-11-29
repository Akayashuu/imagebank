use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const WRAPPED_SECRETS: &[(&str, &str)] = &[
    (
        "https://art.blob.core.windows.net/c/a.png?sv=2022-11-02&sig=AbCdEf0123456789%2BgHiJ\nZq7LeakMark0123456789%3D\nsnowy peaks at dawn",
        "https://art.blob.core.windows.net/c/a.png?sv=2022-11-02&sig=[redacted]\nsnowy peaks at dawn",
    ),
    (
        "https://a.blob.core.windows.net/c?sv=2022&sig=AbCdEf0123456789\n  Zq7LeakMark0123456789abcdef\n  9xYz%3D&se=2030-01-01T00%3A00Z\na red fox",
        "https://a.blob.core.windows.net/c?sv=2022&sig=[redacted]\na red fox",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\r\nZq7LeakMark01234567==\r\nnext line",
        "https://a/c?sig=[redacted]\r\nnext line",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZq7LeakMark9=\nnext line",
        "https://a/c?sig=[redacted]\nnext line",
    ),
    (
        "AccountKey=Zq7LeakMarkAbCdEf0123456789+/abcdefABCDEF\nZq7LeakMark0123456789+/ABCDEFabcdef==\nthe image shows a lake",
        "AccountKey=[redacted]\nthe image shows a lake",
    ),
    (
        "DefaultEndpointsProtocol=https;AccountName=art;AccountKey=AbCdEf0123456789+/AbCdEf01234567\n89+/Zq7LeakMarkAbCdEf0123456789==;EndpointSuffix=core.windows.net\nnext",
        "DefaultEndpointsProtocol=https;AccountName=art;AccountKey=[redacted]\nnext",
    ),
    (
        "Endpoint=sb://art.servicebus.windows.net/;SharedAccessKey=AbCdEf0123456789+/AbCdEf\n    Zq7LeakMark0123456789AbCd=\nnext",
        "Endpoint=sb://art.servicebus.windows.net/;SharedAccessKey=[redacted]\nnext",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZq7LeakMark9=\n0123456789abcdef+/ZZ\nnext",
        "https://a/c?sig=[redacted]\n0123456789abcdef+/ZZ\nnext",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZq7LeakMark9%3D\nnext line",
        "https://a/c?sig=[redacted]\nnext line",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZq7LeakMark9%3d\nnext line",
        "https://a/c?sig=[redacted]\nnext line",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZqLeakMarkAbCd+/AbCdEfGh\nnext",
        "https://a/c?sig=[redacted]\nnext",
    ),
    (
        "https://a/c?sig=AbCdEf0123456789\nZqLeakMarkAbCd;AbCd&AbCdEf\nnext",
        "https://a/c?sig=[redacted]\nnext",
    ),
];

#[test]
fn a_secret_value_wrapped_over_several_lines_loses_every_line() {
    let wrong: Vec<(&str, String)> = WRAPPED_SECRETS
        .iter()
        .map(|(text, expected)| (*text, *expected, scrub(text)))
        .filter(|(_, expected, clean)| clean != expected)
        .map(|(text, _, clean)| (text, clean))
        .collect();
    assert_eq!(wrong, Vec::<(&str, String)>::new());
}

const PROSE_AFTER_A_VALUE: &[&str] = &[
    "password: hunter2\n  tail-of-the-secret",
    "password: hunter2\n9xYz%3D&se=2030-01-01",
    "https://a/c?sig=AbCdEf0123456789\nsnowy peaks at dawn",
    "https://a/c?sig=AbCdEf0123456789\nphotorealistic-landscape",
    "https://a/c?sig=AbCdEf0123456789\n4k",
    "https://a/c?sig=AbCdEf0123456789\nsee https://example.com/a/b",
    "https://a/c?sig=AbCdEf0123456789&se=2030\n9xYz0123456789abcdefgh",
    "https://a/c?sig=AbCdEf0123456789 \n9xYz0123456789abcdefgh",
    "token: AbCdEf0123456789+/AbCdEf \n9xYz0123456789abcdefgh",
    "token: a gold coin on a table\n9xYz0123456789abcdefgh",
    "x?sig=abc\nphoto_2024_final_v2_edit",
    "https://a/c?se=2030&sig=abc\nmasterpiece_best_quality_v2",
    "https://a/c?sig=AbCdEf012345678\n0123456789abcdef+/ZZ",
    "my_long_api_password=abc\n0123456789abcdef+/ZZ",
];

#[test]
fn the_line_after_a_value_that_is_not_its_continuation_is_kept() {
    let swallowed: Vec<(&str, String)> = PROSE_AFTER_A_VALUE
        .iter()
        .map(|text| (*text, scrub(text)))
        .filter(|(text, clean)| {
            let next_line = text.lines().nth(1).unwrap_or_default();
            !clean.ends_with(next_line)
        })
        .collect();
    assert_eq!(swallowed, Vec::<(&str, String)>::new());
}

#[test]
fn a_short_last_piece_without_padding_ends_the_value_before_it() {
    let text = format!("https://a/c?sig=AbCdEf0123456789\n0123456789abcdefgh\n{MARKER}9\nnext");
    assert_eq!(
        scrub(&text),
        format!("https://a/c?sig=[redacted]\n{MARKER}9\nnext")
    );
}

#[test]
fn scrubbing_wrapped_values_twice_is_the_same_as_once() {
    for text in WRAPPED_SECRETS
        .iter()
        .map(|(text, _)| *text)
        .chain(PROSE_AFTER_A_VALUE.iter().copied())
    {
        let once = scrub(text);
        assert_eq!(scrub(&once), once, "{text:?}");
    }
}
