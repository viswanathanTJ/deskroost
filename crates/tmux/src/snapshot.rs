//! Turns what tmux says about a pane into bytes that rebuild it in an empty terminal.

use std::io::Write;

use bytes::{Bytes, BytesMut};

use crate::track::Tracker;
use crate::wire::{quote, unescape};

const SCROLLBACK: u32 = 2000;

/// Number of replies to [`command`].
pub const REPLIES: usize = 5;

const FIELDS: [&str; 26] = [
    "pane_width",
    "pane_height",
    "cursor_x",
    "cursor_y",
    "alternate_on",
    "alternate_saved_x",
    "alternate_saved_y",
    "scroll_region_upper",
    "scroll_region_lower",
    "origin_flag",
    "insert_flag",
    "wrap_flag",
    "cursor_flag",
    "keypad_cursor_flag",
    "keypad_flag",
    "mouse_standard_flag",
    "mouse_button_flag",
    "mouse_all_flag",
    "mouse_utf8_flag",
    "mouse_sgr_flag",
    "pane_key_mode",
    "cursor_shape",
    "cursor_blinking",
    "pane_tabs",
    // Empty before tmux 3.7 and 3.8.
    "bracket_paste_flag",
    "pane_private_modes",
];

/// One command line, so tmux runs all of it before it reads more pane output.
pub fn command(pane: u32) -> String {
    let format = FIELDS.map(|f| format!("#{{{f}}}")).join("\t");
    let format = quote(format.as_bytes());
    let capture = format!("capture-pane -p -t %{pane}");
    format!(
        "display-message -p -t %{pane} {format} ; {capture} -e -N -S -{SCROLLBACK} ; \
         {capture} -e -N -a -q ; {capture} -P -C ; \
         {capture} -e -N -S '#{{cursor_y}}' -E '#{{cursor_y}}'"
    )
}

pub struct Snapshot {
    pub cols: u16,
    pub rows: u16,
    pub data: Bytes,
}

/// `None` when tmux answered in a form this code does not know.
pub fn build(replies: &[Bytes], track: &mut Tracker) -> Option<Snapshot> {
    let [fields, screen, saved, pending, cursor_row, ..] = replies else {
        return None;
    };
    let fields = std::str::from_utf8(fields).ok()?.trim_end_matches('\n');
    let fields: Vec<&str> = fields.split('\t').collect();
    let fields: [&str; FIELDS.len()] = fields.try_into().ok()?;
    let [cols, rows, x, y, alternate, saved_x, saved_y, ..] = fields;
    let [.., tabs, bracketed_paste, private_modes] = fields;
    let [
        upper,
        lower,
        origin,
        insert,
        wrap,
        cursor,
        app_cursor,
        app_keypad,
        mouse_standard,
        mouse_button,
        mouse_all,
        mouse_utf8,
        mouse_sgr,
        key_mode,
        shape,
        blinking,
    ] = fields[7..23].try_into().ok()?;
    let (cols, rows): (u16, u16) = (cols.parse().ok()?, rows.parse().ok()?);
    let (x, y): (u16, u16) = (x.parse().ok()?, y.parse().ok()?);
    let (upper, lower): (u16, u16) = (upper.parse().ok()?, lower.parse().ok()?);
    let on = |flag: &str| flag == "1";

    if matches!(bracketed_paste, "0" | "1") {
        track.bracketed_paste = Some(on(bracketed_paste));
    }
    if !private_modes.is_empty() {
        let has = |mode| Some(private_modes.split(',').any(|m| m == mode));
        track.bracketed_paste = has("2004");
        track.focus_events = has("1004");
    }

    let screen = lines(screen);
    let (history, visible) = screen.split_at(screen.len().checked_sub(rows.into())?);

    let mut out = Out(Vec::with_capacity(
        replies.iter().map(Bytes::len).sum::<usize>() + 1024,
    ));
    // CAN ends a sequence the viewer was in the middle of, then a full reset. Captured line drawing
    // uses SO and SI, which need G1 set.
    out.raw(b"\x18\x1bc\x1b)0");
    let stops: Vec<u16> = tabs.split(',').filter_map(|t| t.parse().ok()).collect();
    if stops != (8..cols).step_by(8).collect::<Vec<_>>() {
        out.raw(b"\x1b[3g");
        for stop in stops {
            out.put(format_args!("\x1b[{}G\x1bH", u32::from(stop) + 1));
        }
        out.raw(b"\r");
    }
    if on(alternate) {
        let saved = lines(saved);
        out.rows(history.iter().chain(&saved).copied(), rows);
        if let (Ok(x), Ok(y)) = (saved_x.parse::<u16>(), saved_y.parse::<u16>()) {
            out.cursor(x, y);
        }
        out.raw(b"\x1b[?1049h\x1b[H");
        out.rows(visible.iter().copied(), rows);
    } else {
        out.rows(screen.iter().copied(), rows);
    }
    out.raw(b"\x1b[m\x0f");

    if (upper, lower) != (0, rows.saturating_sub(1)) {
        out.put(format_args!(
            "\x1b[{};{}r",
            u32::from(upper) + 1,
            u32::from(lower) + 1
        ));
    }
    let mut top = 0;
    if on(origin) {
        out.raw(b"\x1b[?6h");
        top = upper;
    }
    if x < cols {
        out.cursor(x, y.saturating_sub(top));
    } else {
        // The cursor waits past the last column. Only printing the full row again gets it there.
        out.cursor(0, y.saturating_sub(top));
        out.raw(lines(cursor_row).first().copied().unwrap_or_default());
        out.raw(b"\x1b[m\x0f");
    }

    for (set, sequence) in [
        (on(insert), "\x1b[4h"),
        (!on(wrap), "\x1b[?7l"),
        (!on(cursor), "\x1b[?25l"),
        (on(app_cursor), "\x1b[?1h"),
        (on(app_keypad), "\x1b="),
        (on(mouse_standard), "\x1b[?1000h"),
        (on(mouse_button), "\x1b[?1002h"),
        (on(mouse_all), "\x1b[?1003h"),
        (on(mouse_utf8), "\x1b[?1005h"),
        (on(mouse_sgr), "\x1b[?1006h"),
        (key_mode == "Ext 1", "\x1b[>4;1m"),
        (key_mode == "Ext 2", "\x1b[>4;2m"),
        (track.bracketed_paste == Some(true), "\x1b[?2004h"),
        (track.focus_events == Some(true), "\x1b[?1004h"),
    ] {
        if set {
            out.raw(sequence.as_bytes());
        }
    }
    let shape = match shape {
        "block" => 2,
        "underline" => 4,
        "bar" => 6,
        _ => 0,
    };
    if shape != 0 {
        out.put(format_args!("\x1b[{} q", shape - u8::from(on(blinking))));
    }

    let mut unfinished = BytesMut::new();
    unescape(
        pending.strip_suffix(b"\n").unwrap_or(pending),
        &mut unfinished,
    );
    out.raw(&unfinished);
    out.raw(track.cut());
    Some(Snapshot {
        cols,
        rows,
        data: out.0.into(),
    })
}

fn lines(body: &[u8]) -> Vec<&[u8]> {
    let body = body.strip_suffix(b"\n").unwrap_or(body);
    body.split(|b| *b == b'\n').collect()
}

struct Out(Vec<u8>);

impl Out {
    fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn put(&mut self, text: std::fmt::Arguments<'_>) {
        // Writing to a Vec cannot fail.
        let _ = self.0.write_fmt(text);
    }

    fn cursor(&mut self, x: u16, y: u16) {
        self.put(format_args!(
            "\x1b[{};{}H",
            u32::from(y) + 1,
            u32::from(x) + 1
        ));
    }

    /// Prints rows from the top of a screen, scrolling once it is full.
    fn rows<'a>(&mut self, lines: impl Iterator<Item = &'a [u8]>, rows: u16) {
        for (n, line) in lines.enumerate() {
            if n >= usize::from(rows) {
                // Colours run on from line to line in a capture. A scroll would paint the new row
                // with the current background, so scroll without colour and then take it back. The
                // row is named, because xterm.js moves the saved cursor up with the scrolled text.
                self.put(format_args!("\x1b7\x1b[m\n\x1b8\x1b[{rows};1H"));
            } else if n > 0 {
                self.raw(b"\r\n");
            }
            self.raw(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page's tests read this file with xterm.js, which differs from tmux in small ways.
    #[test]
    fn a_long_history_for_the_page() {
        let lines: Vec<String> = (1..=40)
            .map(|n| match n % 10 {
                0 => format!("\x1b[41mline {n}"),
                1 => format!("line {n}\x1b[m"),
                _ => format!("line {n}"),
            })
            .collect();
        let mut out = Out(b"\x18\x1bc\x1b)0".to_vec());
        out.rows(lines.iter().map(String::as_bytes), 6);
        let text = String::from_utf8(out.0).unwrap_or_default();
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/history.sample");
        if std::env::var_os("UPDATE_SAMPLES").is_some() {
            std::fs::write(file, &text).unwrap_or_default();
        }
        assert_eq!(std::fs::read_to_string(file).unwrap_or_default(), text);
    }
}
