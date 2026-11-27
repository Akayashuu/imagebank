use super::super::keyed::hex_character;

const ESCAPE_LENGTH: usize = 6;

#[derive(Clone, Copy, Default)]
pub(super) struct Unescaper {
    held: [char; ESCAPE_LENGTH],
    pub(super) held_length: usize,
}

impl Unescaper {
    pub(super) fn feed(&mut self, character: char, emit: &mut impl FnMut(char)) {
        match self.held_length {
            0 if character == '\\' => self.hold(character),
            0 => emit(character),
            1 if character == 'u' => self.hold(character),
            2..=5 if character.is_ascii_hexdigit() => {
                self.hold(character);
                if self.held_length == ESCAPE_LENGTH {
                    self.resolve(emit);
                }
            }
            _ => {
                self.flush(emit);
                self.feed(character, emit);
            }
        }
    }

    fn hold(&mut self, character: char) {
        if let Some(slot) = self.held.get_mut(self.held_length) {
            *slot = character;
            self.held_length = self.held_length.saturating_add(1);
        }
    }

    fn resolve(&mut self, emit: &mut impl FnMut(char)) {
        let hex: String = self.held.iter().skip(2).collect();
        match hex_character(&hex) {
            Some(decoded) => {
                self.held_length = 0;
                emit(decoded);
            }
            None => self.flush(emit),
        }
    }

    pub(super) fn flush(&mut self, emit: &mut impl FnMut(char)) {
        let length = self.held_length;
        self.held_length = 0;
        for character in self.held.iter().take(length) {
            emit(*character);
        }
    }
}
