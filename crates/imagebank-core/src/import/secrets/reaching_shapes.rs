mod snowflake;
mod userinfo;

#[cfg(test)]
use std::cell::Cell;

use regex::{Captures, Regex};

use self::snowflake::EncodedSnowflake;
use self::userinfo::{SCHEMELESS_USERINFO, holds_a_user_to_redact};

use super::keyed::{REDACTED, cover, keyed_spans, redact_keyed_values, redact_spans};
use super::wrapped_value::WrappedValue;

const PRIVATE_KEY_BLOCK: &str = r"(?is)-{2,}[ \t]*BEGIN[ \t]+[A-Z0-9 \t]*PRIVATE[ \t]+KEY.*?(?:-{2,}[ \t]*END[ \t]+[A-Z0-9 \t]*PRIVATE[ \t]+KEY[A-Z0-9 \t]*-{2,}|\z)";

const DASHLESS_PRIVATE_KEY_BLOCK: &str = r"(?s)BEGIN[ \t]+(?:[A-Z0-9]+[ \t]+)*?PRIVATE[ \t]+KEY(?:[ \t]+BLOCK)?[ \t]*(?:(?:\r?\n|\\n)[ \t]*(?:[A-Za-z-]+:[^\r\n\\]*)?)*?(?:\r?\n|\\n)[ \t]*[A-Za-z0-9+/=]{40,}.*?(?:END[ \t]+(?:[A-Z0-9]+[ \t]+)*?PRIVATE[ \t]+KEY(?:[ \t]+BLOCK)?|\z)";

const PUTTY_KEY_FILE: &str = r"(?s)PuTTY-User-Key-File-[0-9]+:.*?(?:Private-MAC:[ \t]*[A-Fa-f0-9]*|\z)";

const URL_USERINFO_WITH_PASSWORD: &str = r"(?i)([a-z][a-z0-9+.-]*://)[^\s/@:]*:[^\s?#]*@";

const URL_USERINFO: &str = r"(?i)([a-z][a-z0-9+.-]*://)[^\s/@]+@";

const URL_USERINFO_WITH_PASSWORD_IN_VIEW: &str =
    r"(?i)[a-z][a-z0-9+.-]*://(?P<replaced>[^\s/@:]*:[^\s?#]*)(?P<tail>@)";

const URL_USERINFO_IN_VIEW: &str = r"(?i)[a-z][a-z0-9+.-]*://(?P<replaced>[^\s/@]+)(?P<tail>@)";

const DISCORD_BOT_TOKEN: &str = r"\b[MNO][A-Za-z0-9_-]{23,27}\.[A-Za-z0-9_-]{6}\.[A-Za-z0-9_-]{27,}";

const SAS_SIGNATURE: &str = r#"([?&;]sig=)[^&#\s"'<>)}\[\]]+"#;

const SAS_SIGNATURE_REPLACEMENT: &str = "${1}[redacted]";

const TELEGRAM_BOT_TOKEN: &str = r"[0-9]{8,10}:AA[A-Za-z0-9_-]{33,}";

const PREFIXED_TOKENS: &str = concat!(
    r"\b(?:",
    r"npm_[A-Za-z0-9]{36,}",
    r"|pypi-AgE[A-Za-z0-9_-]{16,}",
    r"|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
    r"|ya29\.[A-Za-z0-9_-]{20,}",
    r"|do[opr]_v1_[A-Za-z0-9]{32,}",
    r"|glsa_[A-Za-z0-9_]{24,}",
    r"|glc_[A-Za-z0-9+/]{32,}={0,2}",
    r"|gl(?:rt|dt|ptt|ft|soat|cbt|imt|agent)-[A-Za-z0-9_-]{20,}",
    r"|xapp-[A-Za-z0-9-]{20,}",
    r"|xoxe(?:\.xox[bp])?-[A-Za-z0-9_-]{8,}",
    r"|ASIA[A-Z0-9]{16}\b",
    r"|shp(?:at|ca|pa|ss)_[A-Fa-f0-9]{32,}",
    r"|sq0(?:atp|csp)-[A-Za-z0-9_-]{22,}",
    r"|hv[sb]\.[A-Za-z0-9_-]{24,}",
    r"|dp\.(?:pt|st|sa|ct|scim|audit)\.[A-Za-z0-9]{40,}",
    r"|PMAK-[A-Fa-f0-9]{24}-[A-Fa-f0-9]{34,}\b",
    r"|lin_api_[A-Za-z0-9]{40,}",
    r"|pscale_(?:tkn|pw|oauth)_[A-Za-z0-9=._-]{32,}",
    r"|dckr_pat_[A-Za-z0-9_-]{20,}",
    r"|ATATT3[A-Za-z0-9_=-]{50,}",
    r"|GOCSPX-[A-Za-z0-9_-]{24,}",
    r"|whsec_[A-Za-z0-9+/=]{24,}",
    r"|sntry[su]_[A-Za-z0-9+/=_-]{40,}",
    r"|NRAK-[A-Z0-9]{27,}",
    r"|AGE-SECRET-KEY-1[0-9A-Z]{58,}",
    r"|dapi[a-f0-9]{32,}",
    r"|key-[a-f0-9]{32,}",
    r"|SK[A-Fa-f0-9]{32,}",
    r"|sk\.eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}",
    r"|pul-[a-f0-9]{40,}",
    r"|figd_[A-Za-z0-9_-]{40,}",
    r"|ntn_[0-9]{11}[A-Za-z0-9]{32,}",
    r"|sbp_[a-f0-9]{40,}",
    r"|r8_[A-Za-z0-9]{37,}",
    r"|gsk_[A-Za-z0-9]{52,}",
    r"|pplx-[A-Za-z0-9]{48,}",
    r"|xai-[A-Za-z0-9]{70,}",
    r"|lsv2_(?:pt|sk)_[a-f0-9]{32}_[a-f0-9]{10,}",
    r"|rubygems_[a-f0-9]{48,}",
    r"|HRKU-[A-Za-z0-9_-]{40,}",
    r")",
);

pub(super) struct Shape {
    pub(super) pattern: &'static str,
    replacement: &'static str,
    pub(super) accepts: fn(&str) -> bool,
    reach: Reach,
}

#[derive(Clone, Copy)]
enum Reach {
    MatchEnd,
    WrappedLines,
}

impl Reach {
    fn end(self, wrapped: &mut WrappedValue, text: &str, value_start: usize, match_end: usize) -> usize {
        match self {
            Self::MatchEnd => match_end,
            Self::WrappedLines => wrapped.end_of_parameter(text, value_start, match_end),
        }
    }
}

impl Shape {
    const fn always(pattern: &'static str, replacement: &'static str) -> Self {
        Self {
            pattern,
            replacement,
            accepts: |_| true,
            reach: Reach::MatchEnd,
        }
    }
}

fn is_not_redacted(userinfo: &str) -> bool {
    userinfo != REDACTED
}

fn first_part_is_a_snowflake(token: &str) -> bool {
    token
        .split('.')
        .next()
        .is_some_and(|first| EncodedSnowflake::of_token(first).is_a_snowflake())
}

const KEPT_TAIL: &str = "tail";

const REPLACED: &str = "replaced";

#[cfg(test)]
thread_local! {
    pub(super) static APPLIED_REWRITES: Cell<usize> = const { Cell::new(0) };
}

const PREFIXED_TOKEN_SHAPE: Shape = Shape::always(PREFIXED_TOKENS, REDACTED);

const DISCORD_BOT_TOKEN_SHAPE: Shape = Shape {
    pattern: DISCORD_BOT_TOKEN,
    replacement: REDACTED,
    accepts: first_part_is_a_snowflake,
    reach: Reach::MatchEnd,
};

const TELEGRAM_BOT_TOKEN_SHAPE: Shape = Shape::always(TELEGRAM_BOT_TOKEN, REDACTED);

const SCHEMELESS_USERINFO_SHAPE: Shape = Shape {
    pattern: SCHEMELESS_USERINFO,
    replacement: REDACTED,
    accepts: holds_a_user_to_redact,
    reach: Reach::MatchEnd,
};

const URL_USERINFO_WITH_PASSWORD_IN_VIEW_SHAPE: Shape = Shape {
    pattern: URL_USERINFO_WITH_PASSWORD_IN_VIEW,
    replacement: REDACTED,
    accepts: is_not_redacted,
    reach: Reach::MatchEnd,
};

const URL_USERINFO_IN_VIEW_SHAPE: Shape = Shape {
    pattern: URL_USERINFO_IN_VIEW,
    replacement: REDACTED,
    accepts: is_not_redacted,
    reach: Reach::MatchEnd,
};

pub(super) const DISGUISABLE_SHAPES: [Shape; 6] = [
    URL_USERINFO_WITH_PASSWORD_IN_VIEW_SHAPE,
    URL_USERINFO_IN_VIEW_SHAPE,
    SCHEMELESS_USERINFO_SHAPE,
    PREFIXED_TOKEN_SHAPE,
    DISCORD_BOT_TOKEN_SHAPE,
    TELEGRAM_BOT_TOKEN_SHAPE,
];

const SHAPES: [Shape; 10] = [
    Shape::always(PRIVATE_KEY_BLOCK, REDACTED),
    Shape::always(DASHLESS_PRIVATE_KEY_BLOCK, REDACTED),
    Shape::always(PUTTY_KEY_FILE, REDACTED),
    Shape::always(URL_USERINFO_WITH_PASSWORD, "$1"),
    Shape::always(URL_USERINFO, "$1"),
    SCHEMELESS_USERINFO_SHAPE,
    PREFIXED_TOKEN_SHAPE,
    DISCORD_BOT_TOKEN_SHAPE,
    TELEGRAM_BOT_TOKEN_SHAPE,
    Shape {
        pattern: SAS_SIGNATURE,
        replacement: SAS_SIGNATURE_REPLACEMENT,
        accepts: |_| true,
        reach: Reach::WrappedLines,
    },
];

struct CompiledShape {
    regex: Regex,
    replacement: &'static str,
    accepts: fn(&str) -> bool,
    reach: Reach,
}

pub(super) struct ReachingShapes {
    patterns: Vec<CompiledShape>,
}

impl ReachingShapes {
    pub(super) fn compile() -> Self {
        let patterns = SHAPES
            .iter()
            .filter_map(|shape| {
                Regex::new(shape.pattern).ok().map(|regex| CompiledShape {
                    regex,
                    replacement: shape.replacement,
                    accepts: shape.accepts,
                    reach: shape.reach,
                })
            })
            .collect();
        Self { patterns }
    }

    pub(super) fn redact_with_keyed_values(&self, text: &str) -> Option<String> {
        let rewrite = self.rewrite_of(text);
        if rewrite.0.is_empty() {
            return redact_keyed_values(text);
        }
        #[cfg(test)]
        APPLIED_REWRITES.with(|count| count.set(count.get().saturating_add(1)));
        let rewritten = rewrite.applied_to(text);
        let reach_before = rewrite.moved(&keyed_spans(text));
        let spans = union(&reach_before, &keyed_spans(&rewritten));
        Some(redact_spans(&rewritten, &spans).unwrap_or(rewritten))
    }

    fn rewrite_of(&self, text: &str) -> Rewrite {
        let mut found: Vec<Replacement> = self
            .patterns
            .iter()
            .flat_map(|shape| {
                let mut wrapped = WrappedValue::default();
                shape.regex.captures_iter(text).filter_map(move |captures| {
                    let (start, match_end) = replaced_range(&captures)?;
                    text.get(start..match_end)
                        .filter(|replaced| (shape.accepts)(replaced))?;
                    let mut with = String::new();
                    captures.expand(shape.replacement, &mut with);
                    let end = shape
                        .reach
                        .end(&mut wrapped, text, value_start(&captures, start), match_end);
                    let matched = text.get(start..end).unwrap_or_default();
                    Some(Replacement::new(start, end, matched, with))
                })
            })
            .collect();
        found.sort_by_key(|replacement| replacement.start);
        let mut rewrite = Rewrite(Vec::with_capacity(found.len()));
        for replacement in found {
            rewrite.push(replacement);
        }
        rewrite.place();
        rewrite
    }
}

fn value_start(captures: &Captures<'_>, replaced_start: usize) -> usize {
    captures.name(REPLACED).map_or_else(
        || captures.get(1).map_or(replaced_start, |label| label.end()),
        |replaced| replaced.start(),
    )
}

pub(super) fn replaced_range(captures: &Captures<'_>) -> Option<(usize, usize)> {
    let whole = captures.get(0)?;
    let start = captures
        .name(REPLACED)
        .map_or(whole.start(), |replaced| replaced.start());
    let end = captures.name(KEPT_TAIL).map_or(whole.end(), |tail| tail.start());
    Some((start, end))
}

fn seal(with: &mut String) {
    if !with.ends_with(REDACTED) {
        with.push_str(REDACTED);
    }
}

struct Replacement {
    start: usize,
    end: usize,
    with: String,
    kept: usize,
    new_start: usize,
}

impl Replacement {
    fn new(start: usize, end: usize, matched: &str, with: String) -> Self {
        let kept = matched
            .char_indices()
            .zip(with.chars())
            .find(|((_, original), replaced)| original != replaced)
            .map_or_else(|| matched.len().min(with.len()), |((index, _), _)| index);
        Self {
            start,
            end,
            with,
            kept,
            new_start: start,
        }
    }

    fn landing(&self, position: usize) -> usize {
        self.new_start
            .saturating_add(position.saturating_sub(self.start).min(self.kept))
    }

    fn new_end(&self) -> usize {
        self.new_start.saturating_add(self.with.len())
    }
}

struct Rewrite(Vec<Replacement>);

impl Rewrite {
    fn push(&mut self, next: Replacement) {
        match self.0.last_mut() {
            Some(last) if next.start < last.end => {
                if next.with.ends_with(REDACTED) || next.end > last.end {
                    seal(&mut last.with);
                }
                last.end = last.end.max(next.end);
            }
            _ => self.0.push(next),
        }
    }

    fn place(&mut self) {
        let (mut old_end, mut new_end) = (0, 0);
        for replacement in &mut self.0 {
            replacement.new_start = replacement.start.saturating_sub(old_end).saturating_add(new_end);
            old_end = replacement.end;
            new_end = replacement.new_end();
        }
    }

    fn applied_to(&self, text: &str) -> String {
        let mut clean = String::with_capacity(text.len());
        let mut copied = 0;
        for replacement in &self.0 {
            clean.push_str(text.get(copied..replacement.start).unwrap_or_default());
            clean.push_str(&replacement.with);
            copied = replacement.end;
        }
        clean.push_str(text.get(copied..).unwrap_or_default());
        clean
    }

    fn moved(&self, spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
        spans
            .iter()
            .map(|&(start, end)| (self.moved_start(start), self.moved_end(end)))
            .collect()
    }

    fn moved_start(&self, position: usize) -> usize {
        let passed = self.0.partition_point(|replacement| replacement.end <= position);
        match self.0.get(passed) {
            Some(replacement) if replacement.start <= position => replacement.landing(position),
            _ => self.shifted(passed, position),
        }
    }

    fn moved_end(&self, position: usize) -> usize {
        let passed = self.0.partition_point(|replacement| replacement.end < position);
        match self.0.get(passed) {
            Some(replacement) if replacement.start < position => replacement.new_end(),
            _ => self.shifted(passed, position),
        }
    }

    fn shifted(&self, passed: usize, position: usize) -> usize {
        passed
            .checked_sub(1)
            .and_then(|last| self.0.get(last))
            .map_or(position, |last| {
                position.saturating_sub(last.end).saturating_add(last.new_end())
            })
    }
}

fn union(first: &[(usize, usize)], second: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut merged = Vec::with_capacity(first.len().saturating_add(second.len()));
    let (mut left, mut right) = (first.iter().peekable(), second.iter().peekable());
    loop {
        let next = match (left.peek(), right.peek()) {
            (Some(earlier), Some(later)) if earlier.0 <= later.0 => left.next(),
            (Some(_) | None, Some(_)) => right.next(),
            (Some(_), None) => left.next(),
            (None, None) => None,
        };
        let Some(&span) = next else {
            return merged;
        };
        cover(&mut merged, span);
    }
}

#[cfg(test)]
#[test]
fn the_sas_replacement_ends_with_the_redaction_marker() {
    assert!(SAS_SIGNATURE_REPLACEMENT.ends_with(REDACTED));
}

#[cfg(test)]
#[test]
fn every_reaching_shape_compiles() {
    assert_eq!(ReachingShapes::compile().patterns.len(), SHAPES.len());
}
