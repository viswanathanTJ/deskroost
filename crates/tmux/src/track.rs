//! What tmux does not tell: modes that older versions keep to themselves, and a character cut in half
//! at the end of the output so far.

#[derive(Default)]
pub struct Tracker {
    state: State,
    params: Vec<u8>,
    /// The start of a UTF-8 character whose rest has not arrived.
    cut: Vec<u8>,
    /// `None` until the program was seen setting it.
    pub bracketed_paste: Option<bool>,
    pub focus_events: Option<bool>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    Csi,
    /// OSC, DCS and the like: text up to BEL or ESC.
    String,
}

impl Tracker {
    /// Output was missed, so what a half sequence would continue is unknown.
    pub fn gap(&mut self) {
        self.state = State::Ground;
        self.cut.clear();
    }

    /// Bytes of an unfinished character. tmux reports unfinished escape sequences itself.
    pub fn cut(&self) -> &[u8] {
        if self.state == State::Ground {
            &self.cut
        } else {
            &[]
        }
    }

    pub fn feed(&mut self, data: &[u8]) {
        self.track_cut(data);
        let mut rest = data;
        while !rest.is_empty() {
            if self.state == State::Ground {
                match rest.iter().position(|b| *b == 0x1b) {
                    Some(n) => {
                        rest = &rest[n + 1..];
                        self.state = State::Escape;
                    }
                    None => return,
                }
                continue;
            }
            let b = rest[0];
            rest = &rest[1..];
            self.step(b);
        }
    }

    fn step(&mut self, b: u8) {
        self.state = match (self.state, b) {
            (_, 0x1b) => State::Escape,
            (_, 0x18 | 0x1a) => State::Ground,
            (State::Escape, b'[') => {
                self.params.clear();
                State::Csi
            }
            (State::Escape, b']' | b'P' | b'X' | b'^' | b'_' | b'k') => State::String,
            (State::Escape, b'c') => {
                self.bracketed_paste = Some(false);
                self.focus_events = Some(false);
                State::Ground
            }
            // Intermediate bytes, as in `ESC ( B`.
            (State::Escape, 0x20..=0x2f) => State::Escape,
            (State::Csi, 0x40..=0x7e) => {
                self.csi(b);
                State::Ground
            }
            (State::Csi, _) => {
                if self.params.len() < 64 {
                    self.params.push(b);
                }
                State::Csi
            }
            (State::String, 0x07) => State::Ground,
            (State::String, _) => State::String,
            (State::Ground | State::Escape, _) => State::Ground,
        };
    }

    fn csi(&mut self, last: u8) {
        let on = match last {
            b'h' => true,
            b'l' => false,
            _ => return,
        };
        let Some(modes) = self.params.strip_prefix(b"?") else {
            return;
        };
        for mode in modes.split(|b| *b == b';') {
            match mode {
                b"2004" => self.bracketed_paste = Some(on),
                b"1004" => self.focus_events = Some(on),
                _ => {}
            }
        }
    }

    fn track_cut(&mut self, data: &[u8]) {
        let start = data.len().saturating_sub(3);
        self.cut.extend_from_slice(&data[start..]);
        let keep = (1..=self.cut.len().min(3)).find(|n| {
            let need = match self.cut[self.cut.len() - n] {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => return false,
            };
            need > *n
        });
        match keep {
            Some(n) => drop(self.cut.drain(..self.cut.len() - n)),
            None => self.cut.clear(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_seen_in_any_split() {
        let raw = b"text\x1b]0;\x1b[?2004l\x07\x1b[?25;2004h\x1b[?1004h\x1b(B\x1bPtmux;x\x1b\\ok";
        for cut in 0..raw.len() {
            let mut t = Tracker::default();
            t.feed(&raw[..cut]);
            t.feed(&raw[cut..]);
            assert_eq!(
                (t.bracketed_paste, t.focus_events),
                (Some(true), Some(true))
            );
        }
        let mut t = Tracker::default();
        t.feed(b"\x1b[?2004h\x1bc");
        assert_eq!(t.bracketed_paste, Some(false));
    }

    #[test]
    fn a_cut_character_is_remembered_until_it_completes() {
        let mut t = Tracker::default();
        t.feed(b"abc\xe2");
        assert_eq!(t.cut(), b"\xe2");
        t.feed(b"\x9c");
        assert_eq!(t.cut(), b"\xe2\x9c");
        t.feed(b"\x93");
        assert_eq!(t.cut(), b"");
        t.feed("é✓".as_bytes());
        assert_eq!(t.cut(), b"");
        t.feed(b"\xf0\x9f\x98");
        assert_eq!(t.cut(), b"\xf0\x9f\x98");
    }
}
