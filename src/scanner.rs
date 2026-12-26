//! Tracks whether a terminal byte stream is between sequences.

#[derive(Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Ground,
    /// Inside a UTF-8 character, with this many bytes still to come.
    Utf8(u8),
    Escape,
    /// `ESC [ ...`
    Csi,
    /// OSC, DCS and similar: text that runs until a terminator.
    Text,
    /// An `ESC` inside `Text`, probably the start of the terminator.
    TextEscape,
}

/// The shell's output arrives in arbitrary chunks, so a chunk can end halfway
/// through an escape sequence or a UTF-8 character. Drawing at such a moment
/// would corrupt it.
#[derive(Default)]
pub struct Scanner {
    state: State,
}

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state = next(self.state, b);
        }
    }

    /// True when it is safe to insert our own output.
    pub fn at_boundary(&self) -> bool {
        self.state == State::Ground
    }
}

fn next(state: State, b: u8) -> State {
    use State::*;
    match (state, b) {
        // CAN and SUB abort any sequence.
        (_, 0x18 | 0x1a) => Ground,
        (Text, 0x1b) => TextEscape,
        (Text, 0x07) | (TextEscape, b'\\') => Ground,
        (Text, _) => Text,
        (_, 0x1b) => Escape,
        (Utf8(1), 0x80..=0xbf) => Ground,
        (Utf8(left), 0x80..=0xbf) => Utf8(left - 1),
        (Ground | Utf8(_), 0xc2..=0xdf) => Utf8(1),
        (Ground | Utf8(_), 0xe0..=0xef) => Utf8(2),
        (Ground | Utf8(_), 0xf0..=0xf4) => Utf8(3),
        (Ground | Utf8(_), _) => Ground,
        (Escape | TextEscape, b'[') => Csi,
        (Escape | TextEscape, b']' | b'P' | b'X' | b'^' | b'_') => Text,
        (Escape | TextEscape, 0x30..=0x7e) => Ground,
        (Escape | TextEscape, _) => Escape,
        (Csi, 0x40..=0x7e) => Ground,
        (Csi, _) => Csi,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boundary_after(bytes: &[u8]) -> bool {
        let mut s = Scanner::default();
        s.feed(bytes);
        s.at_boundary()
    }

    #[test]
    fn complete_input_is_a_boundary() {
        for s in [
            "",
            "hello",
            "안녕",
            "\x1b[31m",
            "\x1b[?25l",
            "\x1b7",
            "\x1b(B",
            "\x1b]0;title\x07",
            "\x1b]0;제목\x1b\\",
            "\x1bPdata\x1b\\",
        ] {
            assert!(boundary_after(s.as_bytes()), "{s:?}");
        }
    }

    #[test]
    fn every_partial_sequence_is_not_a_boundary() {
        for s in [
            "한",
            "🐣",
            "\x1b[38;5;12m",
            "\x1b(B",
            "\x1b]0;제목\x07",
            "\x1bPab\x1b\\",
        ] {
            for end in 1..s.len() {
                assert!(!boundary_after(&s.as_bytes()[..end]), "{s:?} cut at {end}");
            }
        }
    }

    #[test]
    fn recovers_after_cancel_and_invalid_utf8() {
        assert!(boundary_after(b"\x1b[12\x18"));
        assert!(boundary_after(b"\xed\x95a"));
        assert!(!boundary_after(b"\xed\x1b["));
    }
}
