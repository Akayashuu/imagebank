const MIN_WRAPPED_PIECE: usize = 16;

#[derive(Clone, Copy)]
struct Chain {
    start: usize,
    end: usize,
    closed: bool,
}

impl Chain {
    fn covers(&self, line_end: usize) -> bool {
        (self.start..self.end).contains(&line_end) || (line_end == self.end && !self.closed)
    }
}

#[derive(Default)]
pub(super) struct WrappedValue {
    line_end: Option<usize>,
    run_start: usize,
    chain: Option<Chain>,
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
        self.end_of_chain_from(text, line_end)
    }

    pub(super) fn end_of_parameter(&mut self, text: &str, value_start: usize, value_end: usize) -> usize {
        if value_end.saturating_sub(value_start) < MIN_WRAPPED_PIECE {
            return value_end;
        }
        self.end_of_chain_from(text, value_end)
    }

    fn end_of_chain_from(&mut self, text: &str, line_end: usize) -> usize {
        match self.chain {
            Some(chain) if chain.covers(line_end) => chain.end,
            _ => {
                let chain = Self::continuations_after(text, line_end);
                self.chain = Some(chain);
                chain.end
            }
        }
    }

    fn continuations_after(text: &str, start: usize) -> Chain {
        let mut chain = Chain {
            start,
            end: start,
            closed: false,
        };
        while let Some(next) = Continuation::after(text, chain.end) {
            chain.end = next.end;
            if next.closes_the_value {
                chain.closed = true;
                break;
            }
        }
        chain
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
