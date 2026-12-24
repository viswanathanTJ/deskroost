//! Turns raw input into tmux commands that type exactly those bytes.
//!
//! In copy mode and the like, `send-keys` runs key bindings instead of typing. The repeat count is a
//! format, so it can be made invalid in that case: tmux then refuses the command at that very moment
//! and types nothing. `if-shell` would do the same, but tmux 3.6 leaks memory on every use.

use std::fmt::Write;

use bytes::Bytes;

use crate::wire::quote;

/// Each byte sent as hex is a separate argument, and tmux slows down with the square of those.
const HEX_ARGS: usize = 64;
/// Limits for one line, because tmux does nothing else while it runs one.
const HEX: usize = 256;
pub const PIECE: usize = 2048;
/// Shorter printable text is not worth its own command.
const TEXT: usize = 8;

/// The start of the error for a pane that is in a mode.
pub const REFUSED: &[u8] = b"repeat count";

/// Splits off what fits in one [`command`].
pub fn piece(data: &[u8]) -> usize {
    let (mut len, mut hex) = (0, 0);
    while len < data.len().min(PIECE) && hex < HEX {
        let run = printable(&data[len..]);
        if run >= TEXT {
            len += run;
        } else {
            len += 1;
            hex += 1;
        }
    }
    len.min(PIECE).min(data.len())
}

/// A command line and its number of replies.
pub fn command(pane: u32, data: &[u8]) -> (String, usize) {
    let mut line = String::new();
    let mut commands = 0;
    let mut rest = data;
    while !rest.is_empty() {
        let text = printable(rest);
        let len = if text >= TEXT {
            text
        } else {
            let max = rest.len().min(HEX_ARGS);
            (1..max)
                .find(|n| printable(&rest[*n..]) >= TEXT)
                .unwrap_or(max)
        };
        let (now, later) = rest.split_at(len);
        rest = later;
        if commands > 0 {
            line.push_str(" ; ");
        }
        commands += 1;
        // Writing to a String cannot fail.
        let _ = write!(line, "send-keys -t %{pane} -N '#{{?pane_in_mode,mode,1}}' ");
        if text >= TEXT {
            let _ = write!(line, "-l -- {}", quote(now));
        } else {
            line.push_str("-H");
            for byte in now {
                let _ = write!(line, " {byte:02x}");
            }
        }
    }
    (line, commands)
}

/// Pasted text without control characters, so that it can neither end the paste early nor press
/// keys. tmux turns LF into CR.
pub fn pasteable(text: &[u8]) -> Bytes {
    let mut out = Vec::with_capacity(text.len());
    let mut before = 0;
    for &b in text {
        match b {
            b'\n' if before == b'\r' => {}
            b'\r' => out.push(b'\n'),
            b'\t' | b'\n' => out.push(b),
            0..=0x1f | 0x7f => {}
            _ => out.push(b),
        }
        before = b;
    }
    out.into()
}

/// Length of the plain ASCII text at the start. tmux types it unchanged in every keyboard mode.
fn printable(data: &[u8]) -> usize {
    data.iter()
        .take(PIECE)
        .take_while(|b| matches!(b, 0x20..=0x7e))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_control_bytes_share_one_line() {
        let (line, commands) = command(3, b"\x1b[200~echo \"hi\"\r");
        assert_eq!(commands, 3);
        assert_eq!(
            line,
            "send-keys -t %3 -N '#{?pane_in_mode,mode,1}' -H 1b ; \
             send-keys -t %3 -N '#{?pane_in_mode,mode,1}' -l -- \"[200\\176echo \\042hi\\042\" ; \
             send-keys -t %3 -N '#{?pane_in_mode,mode,1}' -H 0d"
        );
    }

    #[test]
    fn pieces_are_bounded_and_never_empty() {
        assert_eq!(piece(b"a"), 1);
        assert_eq!(piece(&[b'x'; 100_000]), PIECE);
        assert_eq!(piece(&[0; 1000]), HEX);
        assert_eq!(piece(b"short\r"), 6);
    }
}
