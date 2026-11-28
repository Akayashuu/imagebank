const MIN_WRAPPED_PIECE: usize = 16;

#[derive(Default)]
pub(super) struct WrappedValue {
    line_end: Option<usize>,
    run_start: usize,
    chain: Option<(usize, usize)>,
}

impl WrappedValue {
    pub(super) fn end_of_keyed(&mut self, text: &str, value_start: usize, line_end: usize) -> usize {
        if self.line_end != Some(line_end) {
            let line = text.get(..line_end).unwrap_or_default();
            self.line_end = Some(line_end);
            self.run_start = line.trim_end_matches(is_value_character).len();
        }
        let tail = line_end.saturating_sub(self.run_start.max(value_start));
        if tail < MIN_WRAPPED_PIECE {
            return line_end;
        }
        match self.chain {
            Some((chain_start, chain_end)) if (chain_start..=chain_end).contains(&line_end) => chain_end,
            _ => {
                let chain_end = Self::end_of_continuations(text, line_end);
                self.chain = Some((line_end, chain_end));
                chain_end
            }
        }
    }

    pub(super) fn end_of_parameter(text: &str, value_end: usize) -> usize {
        Self::end_of_continuations(text, value_end)
    }

    fn end_of_continuations(text: &str, mut end: usize) -> usize {
        while let Some(next) = Continuation::after(text, end) {
            end = next.end;
            if next.closes_the_value {
                break;
            }
        }
        end
    }
}

struct Continuation {
    end: usize,
    closes_the_value: bool,
}

impl Continuation {
    fn after(text: &str, end: usize) -> Option<Self> {
        let rest = text.get(end..)?;
        let after_break = rest
            .strip_prefix("\r\n")
            .or_else(|| rest.strip_prefix(['\n', '\r']))?;
        let line_length = after_break.find(['\n', '\r']).unwrap_or(after_break.len());
        let line = after_break.get(..line_length)?;
        let piece = line.trim_matches([' ', '\t']);
        if piece.is_empty() || !piece.chars().all(is_value_character) || !piece.chars().any(is_encoding_mark)
        {
            return None;
        }
        let closes_the_value = piece.len() < MIN_WRAPPED_PIECE;
        if closes_the_value && !ends_with_padding(piece) {
            return None;
        }
        Some(Self {
            end: end
                .saturating_add(rest.len().saturating_sub(after_break.len()))
                .saturating_add(line_length),
            closes_the_value,
        })
    }
}

fn is_value_character(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            '+' | '/' | '=' | '%' | '&' | ';' | '.' | '_' | '~' | '-'
        )
}

fn is_encoding_mark(character: char) -> bool {
    character.is_ascii_digit() || matches!(character, '+' | '/' | '=' | '%' | '&' | ';')
}

fn ends_with_padding(piece: &str) -> bool {
    piece.ends_with('=') || piece.to_ascii_uppercase().ends_with("%3D")
}
