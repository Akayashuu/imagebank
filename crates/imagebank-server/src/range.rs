use axum::http::{HeaderMap, header::RANGE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Whole,
    Part { start: u64, end: u64 },
    Unsatisfiable,
}

pub(crate) fn delivery(headers: &HeaderMap, length: u64) -> Delivery {
    headers
        .get(RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|spec| single_span(spec, length))
        .unwrap_or(Delivery::Whole)
}

fn single_span(spec: &str, length: u64) -> Option<Delivery> {
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    let last_byte = length.saturating_sub(1);
    if first.is_empty() {
        let suffix: u64 = last.parse().ok()?;
        return Some(match suffix {
            0 => Delivery::Unsatisfiable,
            _ if length == 0 => Delivery::Unsatisfiable,
            _ => Delivery::Part {
                start: length.saturating_sub(suffix),
                end: last_byte,
            },
        });
    }
    let start: u64 = first.parse().ok()?;
    if start >= length {
        return Some(Delivery::Unsatisfiable);
    }
    let end = if last.is_empty() {
        last_byte
    } else {
        let requested: u64 = last.parse().ok()?;
        if requested < start {
            return None;
        }
        requested.min(last_byte)
    };
    Some(Delivery::Part { start, end })
}
