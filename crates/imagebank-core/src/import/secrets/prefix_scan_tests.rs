use std::cell::Cell;

use super::keyed::keyed_spans;
use super::keyed_fold::NAME_SCANS;

const BREAKS: usize = 1_000;

#[test]
fn a_name_that_holds_no_secret_is_scanned_once_per_word_break() {
    let text = "a1".repeat(BREAKS);
    NAME_SCANS.with(|scans| scans.set(0));
    let redacted_spans = keyed_spans(&text);
    let name_scans = NAME_SCANS.with(Cell::get);
    assert_eq!(redacted_spans, Vec::new());
    assert!(name_scans > 0, "no name scan counted");
    assert!(
        name_scans <= BREAKS,
        "{name_scans} name scans for {BREAKS} word breaks"
    );
}
