use super::{KeyScan, Readings};

fn scanned(text: &str) -> KeyScan {
    let mut scan = KeyScan::default();
    for character in text.chars() {
        scan.advance(character);
    }
    scan
}

fn pushed_once_into_one_tail(readings: &Readings, length: usize) -> bool {
    !readings.forked && readings.shared.total == length
}

#[test]
fn a_plain_name_character_is_pushed_once_per_stream() {
    let scan = scanned(&"a".repeat(1000));
    assert!(pushed_once_into_one_tail(&scan.run.names.whole, 1000));
    assert!(pushed_once_into_one_tail(&scan.run.names.last_word, 1000));
    assert!(!scan.run.names.symbol_seen);
}
