//! No error the bank returns renders a host path or OS text.

#[path = "support/every_error.rs"]
mod every_error;

use every_error::{assert_no_host_text, every_error};

#[test]
fn no_error_renders_a_host_path_or_os_text() {
    for error in every_error() {
        assert_no_host_text("Display", &error.to_string());
    }
}
