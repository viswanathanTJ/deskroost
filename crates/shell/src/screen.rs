//! The last part of what a terminal has printed, so that a viewer can come later or fall behind.

use std::collections::VecDeque;

use crate::modes::Modes;

/// Enough for some thousand lines, and still a quick start on a phone.
pub(crate) const KEEP: usize = 384 * 1024;
/// Old output is dropped in blocks of this size.
const SLACK: usize = 64 * 1024;
/// The most that is sent at once.
const PIECE: usize = 32 * 1024;

#[derive(Default)]
pub(crate) struct Screen {
    data: VecDeque<u8>,
    /// Bytes printed since the start.
    end: u64,
    /// Modes at the start of `data`, and at its end.
    first: Modes,
    pub now: Modes,
}

pub(crate) enum Next {
    /// Everything was read.
    Nothing,
    Output(Vec<u8>),
    /// The place is no longer kept.
    Lost,
}

impl Screen {
    pub fn push(&mut self, data: &[u8]) {
        self.now.feed(data);
        self.data.extend(data);
        self.end += data.len() as u64;
        if self.data.len() > KEEP + SLACK {
            self.trim();
        }
    }

    /// Cuts at the start of a line or of a sequence, never inside of one.
    fn trim(&mut self) {
        let least = self.data.len() - KEEP;
        let mut dropped = 0;
        while let Some(b) = self.data.pop_front() {
            self.first.feed(&[b]);
            dropped += 1;
            let clean = b == b'\n' || self.data.front() == Some(&0x1b);
            if dropped >= least && self.first.at_rest() && (clean || dropped > least + SLACK / 2) {
                break;
            }
        }
    }

    fn start(&self) -> u64 {
        self.end - self.data.len() as u64
    }

    /// What a terminal needs to look like this one, and where to read on.
    pub fn whole(&self) -> (Vec<u8>, u64) {
        // CAN ends a sequence the viewer was in the middle of, then a full reset.
        let mut out = b"\x18\x1bc".to_vec();
        out.extend(self.first.sequence());
        out.extend(&self.data);
        (out, self.end)
    }

    pub fn after(&self, at: u64) -> Next {
        if at >= self.end {
            return Next::Nothing;
        }
        let Some(from) = at.checked_sub(self.start()) else {
            return Next::Lost;
        };
        #[allow(clippy::cast_possible_truncation)]
        let from = from as usize;
        Next::Output(self.data.iter().skip(from).take(PIECE).copied().collect())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn old_output_goes_at_the_end_of_a_line() {
        let mut s = Screen::default();
        s.push(b"\x1b[?2004h");
        for n in 0..60_000 {
            s.push(format!("\x1b[32mline {n}\x1b[m ✓\r\n").as_bytes());
        }
        let (whole, end) = s.whole();
        assert!(whole.len() < KEEP + SLACK + 100);
        let text = String::from_utf8(whole).unwrap();
        assert!(text.starts_with("\x18\x1bc\x1b[?2004h\x1b[32mline "));
        assert!(text.ends_with("line 59999\x1b[m ✓\r\n"));
        assert!(matches!(s.after(end), Next::Nothing));
        assert!(matches!(s.after(0), Next::Lost));
    }

    #[test]
    fn a_reader_gets_everything_in_order() {
        let mut s = Screen::default();
        let all: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        s.push(&all);
        let (mut at, mut got) = (0, Vec::new());
        while let Next::Output(piece) = s.after(at) {
            at += piece.len() as u64;
            got.extend(piece);
        }
        assert!(got == all);
    }
}
