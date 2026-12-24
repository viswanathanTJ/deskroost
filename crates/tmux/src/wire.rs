//! The control mode line protocol.

use bytes::{Bytes, BytesMut};

#[derive(Debug, PartialEq)]
pub enum Event {
    /// Raw pane bytes. Output read together is merged per pane.
    Output {
        pane: u32,
        data: Bytes,
    },
    /// The reply to one of our own commands.
    Reply {
        ok: bool,
        body: Bytes,
    },
    /// tmux stopped sending this pane and threw away what was queued.
    Paused(u32),
    /// This client is now attached to that session.
    Attached(u32),
    TreeChanged,
}

#[derive(Default)]
pub struct Parser {
    partial: Vec<u8>,
    block: Option<Block>,
    output: Vec<(u32, BytesMut)>,
}

struct Block {
    /// `time number flags`, repeated by the closing line.
    tag: Vec<u8>,
    body: Vec<u8>,
}

impl Parser {
    pub fn feed(&mut self, mut data: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        while let Some(n) = data.iter().position(|b| *b == b'\n') {
            if self.partial.is_empty() {
                self.line(&data[..n], &mut events);
            } else {
                let mut line = std::mem::take(&mut self.partial);
                line.extend_from_slice(&data[..n]);
                self.line(&line, &mut events);
            }
            data = &data[n + 1..];
        }
        self.partial.extend_from_slice(data);
        self.flush(&mut events);
        events
    }

    fn flush(&mut self, events: &mut Vec<Event>) {
        events.extend(self.output.drain(..).map(|(pane, data)| Event::Output {
            pane,
            data: data.freeze(),
        }));
    }

    fn line(&mut self, line: &[u8], events: &mut Vec<Event>) {
        if let Some(block) = &mut self.block {
            // Pane text can look like any protocol line. Only the exact closing line counts.
            let closing = [(&b"%end "[..], true), (b"%error ", false)]
                .into_iter()
                .find(|(word, _)| line.strip_prefix(*word) == Some(&block.tag[..]));
            let Some((_, ok)) = closing else {
                block.body.extend_from_slice(line);
                block.body.push(b'\n');
                return;
            };
            let block = self.block.take();
            // Flag 0 marks blocks that belong to hooks or to the attach command itself.
            if let Some(block) = block.filter(|b| b.tag.ends_with(b" 1")) {
                self.flush(events);
                events.push(Event::Reply {
                    ok,
                    body: block.body.into(),
                });
            }
            return;
        }
        let (word, rest) = split(line, b' ');
        match word {
            b"%extended-output" => {
                let (pane, rest) = split(rest, b' ');
                if let (Some(pane), Some(at)) =
                    (id(b'%', pane), rest.windows(3).position(|w| w == b" : "))
                {
                    self.append(pane, &rest[at + 3..]);
                }
            }
            b"%output" => {
                let (pane, data) = split(rest, b' ');
                if let Some(pane) = id(b'%', pane) {
                    self.append(pane, data);
                }
            }
            b"%begin" => {
                self.block = Some(Block {
                    tag: rest.to_vec(),
                    body: Vec::new(),
                });
            }
            b"%pause" => {
                if let Some(pane) = id(b'%', rest) {
                    self.flush(events);
                    events.push(Event::Paused(pane));
                }
            }
            b"%session-changed" => {
                if let Some(session) = id(b'$', split(rest, b' ').0) {
                    events.push(Event::Attached(session));
                }
            }
            b"%window-add"
            | b"%window-close"
            | b"%window-renamed"
            | b"%unlinked-window-add"
            | b"%unlinked-window-close"
            | b"%unlinked-window-renamed"
            | b"%layout-change"
            | b"%window-pane-changed"
            | b"%session-renamed"
            | b"%sessions-changed"
            | b"%session-window-changed"
            | b"%client-session-changed"
            | b"%client-detached"
                if events.last() != Some(&Event::TreeChanged) =>
            {
                events.push(Event::TreeChanged);
            }
            _ => {}
        }
    }

    fn append(&mut self, pane: u32, escaped: &[u8]) {
        let at = match self.output.iter().position(|(p, _)| *p == pane) {
            Some(at) => at,
            None => {
                self.output.push((pane, BytesMut::new()));
                self.output.len() - 1
            }
        };
        unescape(escaped, &mut self.output[at].1);
    }
}

fn split(line: &[u8], at: u8) -> (&[u8], &[u8]) {
    match line.iter().position(|b| *b == at) {
        Some(n) => (&line[..n], &line[n + 1..]),
        None => (line, &[]),
    }
}

/// A tmux id: one sigil and decimal digits.
pub fn id(sigil: u8, text: &[u8]) -> Option<u32> {
    let digits = text.strip_prefix(&[sigil])?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Undoes tmux's `\ooo` escaping.
pub fn unescape(mut escaped: &[u8], out: &mut BytesMut) {
    out.reserve(escaped.len());
    while let Some(n) = escaped.iter().position(|b| *b == b'\\') {
        out.extend_from_slice(&escaped[..n]);
        match escaped[n + 1..] {
            [a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] => {
                out.extend_from_slice(&[((a - b'0') << 6) | ((b - b'0') << 3) | (c - b'0')]);
                escaped = &escaped[n + 4..];
            }
            _ => {
                out.extend_from_slice(b"\\");
                escaped = &escaped[n + 1..];
            }
        }
    }
    out.extend_from_slice(escaped);
}

/// Quotes any bytes except NUL as one argument of a command line.
pub fn quote(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() + 2);
    s.push('"');
    for &b in bytes {
        match b {
            b' ' | b'#' | b'{' | b'}' | b',' | b':' | b'/' | b'[' | b']' | b'?' | b'_' | b'-' => {
                s.push(b as char);
            }
            _ if b.is_ascii_alphanumeric() => s.push(b as char),
            _ => {
                // Writing to a String cannot fail.
                let _ = write!(s, "\\{b:03o}");
            }
        }
    }
    s.push('"');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(pane: u32, data: &'static [u8]) -> Event {
        Event::Output {
            pane,
            data: Bytes::from_static(data),
        }
    }

    #[test]
    fn output_is_unescaped_and_merged_across_any_split() {
        let raw = b"%extended-output %3 12 : a\\033[1m\\134 \xc3\n%output %4 x : y\n%extended-output %3 0 : \xa9 : z\n";
        for cut in 0..raw.len() {
            let mut p = Parser::default();
            let (mut three, mut four) = (Vec::new(), Vec::new());
            for part in [&raw[..cut], &raw[cut..]] {
                for e in p.feed(part) {
                    match e {
                        Event::Output { pane: 3, data } => three.extend_from_slice(&data),
                        Event::Output { pane: 4, data } => four.extend_from_slice(&data),
                        e => panic!("{e:?}"),
                    }
                }
            }
            assert_eq!(three, b"a\x1b[1m\\ \xc3\xa9 : z");
            assert_eq!(four, b"x : y");
        }
    }

    #[test]
    fn pane_text_cannot_end_a_reply_or_fake_an_event() {
        let raw = b"%begin 5 7 1\n%end 5 6 1\n%error 5 7 0\n%pause %1\n%output %1 no\n%end 5 7 1\n%output %1 yes\n";
        assert_eq!(
            Parser::default().feed(raw),
            [
                Event::Reply {
                    ok: true,
                    body: Bytes::from_static(
                        b"%end 5 6 1\n%error 5 7 0\n%pause %1\n%output %1 no\n"
                    ),
                },
                out(1, b"yes"),
            ]
        );
    }

    #[test]
    fn output_before_a_reply_stays_before_it() {
        let raw = b"%output %1 a\n%begin 1 1 0\n%end 1 1 0\n%begin 1 2 1\n%error 1 2 1\n%output %1 b\n%pause %1\n";
        assert_eq!(
            Parser::default().feed(raw),
            [
                out(1, b"a"),
                Event::Reply {
                    ok: false,
                    body: Bytes::new()
                },
                out(1, b"b"),
                Event::Paused(1),
            ]
        );
    }

    #[test]
    fn ids_are_strict() {
        assert_eq!(id(b'%', b"%12"), Some(12));
        for bad in [&b"%"[..], b"12", b"%-1", b"%1;kill-server", b"%+1", b"$1"] {
            assert_eq!(id(b'%', bad), None);
        }
    }
}
