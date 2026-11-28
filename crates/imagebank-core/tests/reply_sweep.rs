//! No error the bank returns renders a host path or OS text.

use imagebank_test_support::{ErrorSamples, HostText};

#[test]
fn no_error_renders_a_host_path_or_os_text() {
    for error in ErrorSamples::build().unwrap().into_errors() {
        let rendered = error.to_string();
        assert_eq!(HostText::leaked_in(&rendered), None, "Display leaks: {rendered}");
    }
}
