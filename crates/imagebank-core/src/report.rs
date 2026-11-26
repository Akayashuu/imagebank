use std::error::Error;
use std::fmt;
use std::iter;

/// Renders an error followed by its whole `source` chain, for a human reading a log or a terminal.
///
/// Error types write only their own layer in `Display`; this is the one
/// place that joins the layers, as `outer: middle: root cause`.
///
/// ```
/// use imagebank_core::{Report, Slug};
///
/// let refused = "Ender Bot".parse::<Slug>();
/// let report = refused.map_err(|error| Report(&error).to_string());
/// assert_eq!(report, Err("a name must start with a letter or a digit and hold only a-z, 0-9, '-', '_' and '.'".to_owned()));
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Report<'error>(pub &'error dyn Error);

impl fmt::Display for Report<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string())?;
        iter::successors(self.0.source(), |&error| error.source())
            .try_for_each(|cause| write!(f, ": {cause}"))
    }
}
