//! What a terminal was told to be, as far as a viewer that comes later has to know it.

use std::collections::BTreeMap;

#[derive(Default, Clone)]
pub(crate) struct Modes {
    state: State,
    params: Vec<u8>,
    /// Private modes the program has set or reset, such as 2004 for paste markers.
    private: BTreeMap<u16, bool>,
    keypad: bool,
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

impl Modes {
    /// Not in the middle of an escape sequence.
    pub fn at_rest(&self) -> bool {
        self.state == State::Ground
    }

    pub fn is_on(&self, mode: u16) -> bool {
        self.private.get(&mode) == Some(&true)
    }

    /// True while a full-screen program draws.
    pub fn alternate(&self) -> bool {
        [47, 1047, 1049].into_iter().any(|m| self.is_on(m))
    }

    pub fn feed(&mut self, data: &[u8]) {
        for &b in data {
            if self.state != State::Ground || b == 0x1b {
                self.step(b);
            }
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
                *self = Self::default();
                State::Ground
            }
            (State::Escape, b'=' | b'>') => {
                self.keypad = b == b'=';
                State::Ground
            }
            // Intermediate bytes, as in `ESC ( B`.
            (State::Escape, 0x20..=0x2f) => State::Escape,
            (State::Csi, b'h' | b'l') => {
                self.set(b == b'h');
                State::Ground
            }
            (State::Csi, 0x40..=0x7e) => State::Ground,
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

    fn set(&mut self, on: bool) {
        let Some(modes) = self.params.strip_prefix(b"?") else {
            return;
        };
        let modes = String::from_utf8_lossy(modes);
        for mode in modes.split(';').filter_map(|m| m.parse().ok()) {
            // Programs use a few dozen. More would be nonsense in the output.
            if self.private.len() < 256 {
                self.private.insert(mode, on);
            }
        }
    }

    /// Brings a terminal that was just reset to the same modes.
    pub fn sequence(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (mode, on) in &self.private {
            out.extend(format!("\x1b[?{mode}{}", if *on { 'h' } else { 'l' }).bytes());
        }
        if self.keypad {
            out.extend(b"\x1b=");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_are_seen_in_any_split() {
        let raw = b"text\x1b]0;\x1b[?7l\x07\x1b[?25;2004h\x1b[?1049h\x1b(B\x1bPx;x\x1b\\\x1b=ok";
        for cut in 0..raw.len() {
            let mut m = Modes::default();
            m.feed(&raw[..cut]);
            m.feed(&raw[cut..]);
            assert!(
                m.is_on(2004) && m.alternate() && m.at_rest(),
                "cut at {cut}"
            );
            assert!(m.sequence().ends_with(b"\x1b="));
        }
        let mut m = Modes::default();
        m.feed(b"\x1b[?1049h\x1b[?1049l");
        assert!(!m.alternate());
        m.feed(b"\x1b[?2004h\x1bc");
        assert_eq!(m.sequence(), b"");
        m.feed(b"\x1b[?20");
        assert!(!m.at_rest());
    }
}
