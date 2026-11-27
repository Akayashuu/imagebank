use super::{KeyNames, KeyScan, READINGS, Readings};

fn scanned(text: &str) -> KeyScan {
    let mut scan = KeyScan::default();
    for character in text.chars() {
        scan.advance(character);
    }
    scan
}

fn settled_names(scan: &KeyScan) -> &KeyNames {
    match scan.state {
        super::Head::Kept => &scan.head.names,
        super::Head::Pending | super::Head::InRun { .. } => &scan.run.names,
    }
}

fn tail_totals(readings: &Readings) -> Vec<usize> {
    readings.live_forks().map_or_else(
        || vec![readings.shared.total],
        |forks| forks.iter().map(|tail| tail.total).collect(),
    )
}

fn most_pushes(readings: &Readings) -> usize {
    tail_totals(readings).into_iter().max().unwrap_or_default()
}

fn pushed_once_into_one_tail(readings: &Readings, length: usize) -> bool {
    !readings.forked && readings.shared.total == length
}

#[test]
fn a_plain_name_character_is_pushed_once_per_stream() {
    let scan = scanned(&"a".repeat(1000));
    assert!(pushed_once_into_one_tail(&scan.run.names.whole, 1000));
    assert!(pushed_once_into_one_tail(&scan.run.names.last_word, 1000));
    assert!(!scan.run.names.restarts.seen);
}

#[test]
fn a_forking_name_pushes_each_character_once_into_each_reading() {
    for (unit, folded_per_unit) in [
        ("1 ", 1),
        ("a1_", 2),
        ("a$_", 2),
        ("a@_", 2),
        ("a1", 2),
        ("@p@s$_", 5),
        ("$p", 2),
        ("\\u0024p", 2),
        ("$pass ", 5),
    ] {
        let scan = scanned(&unit.repeat(1000));
        let names = settled_names(&scan);
        let expected = folded_per_unit * 1000;
        assert!(names.whole.forked, "{unit:?} never forked");
        assert!(
            tail_totals(&names.whole).iter().all(|total| *total == expected),
            "{unit:?}: whole tails {:?}, expected {expected} each",
            tail_totals(&names.whole)
        );
        for (stream, readings) in [
            ("last word", &names.last_word),
            ("after the last symbol", &names.after_last_symbol),
        ]
        .into_iter()
        .chain(
            names
                .restarts
                .readings
                .iter()
                .map(|readings| ("after a symbol run", readings)),
        ) {
            assert!(
                most_pushes(readings) <= expected,
                "{unit:?}: {stream} holds {} pushes, more than the {expected} characters",
                most_pushes(readings)
            );
        }
    }
}

#[test]
fn a_reading_after_a_symbol_run_stops_once_longer_than_any_pass_word() {
    let overgrown: Vec<(&str, Vec<usize>)> = [
        "a$",
        "a@_",
        "ab$$",
        "abcdefgh@",
        "@p@s$_",
        "$p",
        "\\u0024p",
        "$pass ",
    ]
    .into_iter()
    .map(|unit| {
        let scan = scanned(&unit.repeat(1000));
        let names = settled_names(&scan);
        (unit, names.restarts.readings.iter().map(most_pushes).collect())
    })
    .filter(|(_, pushes): &(&str, Vec<usize>)| {
        pushes.iter().any(|total| *total > 2 * *super::LONGEST_PASS_WORD)
    })
    .collect();
    assert!(
        overgrown.is_empty(),
        "readings after symbol runs hold too many pushes: {overgrown:?}"
    );
}

#[test]
fn a_quote_after_each_digit_keeps_one_character_in_the_settled_run() {
    let scan = scanned(&"1\"".repeat(1000));
    let names = settled_names(&scan);
    assert_eq!(tail_totals(&names.whole), vec![1; READINGS]);
}
