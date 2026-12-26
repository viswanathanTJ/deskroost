//! A file at a fixed address, for looking at it in the browser.

use axum::http::{HeaderMap, HeaderValue, header};

/// What a browser may do with a file. A file is never trusted: it could come from anywhere, and it
/// has the address of the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// A page of its own. Without `allow-same-origin` it has no login, no storage of the hub, and
    /// the hub refuses its requests.
    Page,
    /// Browsers show no PDF inside a sandbox. Their viewer runs no script of the hub's address.
    Pdf,
    /// Opened alone, a browser asks for a video once more from the page it makes around it. In a
    /// sandbox that page has no login, so it would never play. No scripts either.
    Media,
    /// No scripts at all.
    Still,
}

impl Trust {
    pub fn policy(self) -> HeaderValue {
        HeaderValue::from_static(match self {
            Self::Page => {
                "sandbox allow-scripts allow-forms allow-modals allow-downloads allow-popups \
                 allow-popups-to-escape-sandbox; frame-ancestors 'self'"
            }
            Self::Pdf => "frame-ancestors 'self'",
            Self::Media => {
                "default-src 'none'; style-src 'unsafe-inline'; media-src 'self'; \
                 frame-ancestors 'self'"
            }
            Self::Still => {
                "default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:; \
                 sandbox; frame-ancestors 'self'"
            }
        })
    }
}

/// By the ending. `None`: only a look inside can tell.
pub fn kind(name: &str) -> Option<(&'static str, Trust)> {
    let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
    let still = |t| Some((t, Trust::Still));
    let media = |t| Some((t, Trust::Media));
    match ending.as_str() {
        "html" | "htm" => Some(("text/html; charset=utf-8", Trust::Page)),
        "pdf" => Some(("application/pdf", Trust::Pdf)),
        "png" => still("image/png"),
        "jpg" | "jpeg" => still("image/jpeg"),
        "gif" => still("image/gif"),
        "webp" => still("image/webp"),
        "avif" => still("image/avif"),
        "bmp" => still("image/bmp"),
        "ico" => still("image/x-icon"),
        "svg" => still("image/svg+xml"),
        "mp4" | "m4v" => media("video/mp4"),
        "webm" => media("video/webm"),
        "ogv" => media("video/ogg"),
        "mov" => media("video/quicktime"),
        "mkv" => media("video/x-matroska"),
        "mp3" => media("audio/mpeg"),
        "m4a" => media("audio/mp4"),
        "ogg" | "oga" | "opus" => media("audio/ogg"),
        "wav" => media("audio/wav"),
        "flac" => media("audio/flac"),
        _ => None,
    }
}

/// Whether the start of a file is text. The end may cut a character in two.
pub fn is_text(start: &[u8]) -> bool {
    !start.contains(&0)
        && std::str::from_utf8(start).map_or_else(|e| e.error_len().is_none(), |_| true)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// First byte, and the one after the last.
    Some(u64, u64),
    Outside,
}

/// Videos and PDFs are read in parts. A header that is not understood means the whole file.
pub fn part(headers: &HeaderMap, size: u64) -> Part {
    let asked = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'));
    let Some((from, to)) = asked else {
        return Part::Whole;
    };
    let (start, end) = match (from.parse::<u64>(), to.parse::<u64>()) {
        (Ok(a), Ok(b)) if a <= b => (a, b.saturating_add(1).min(size)),
        (Ok(a), Err(_)) if to.is_empty() => (a, size),
        (Err(_), Ok(last)) if from.is_empty() => (size.saturating_sub(last), size),
        _ => return Part::Whole,
    };
    if start < end {
        Part::Some(start, end)
    } else {
        Part::Outside
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts() {
        let p = |range: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(header::RANGE, HeaderValue::from_static(range));
            part(&h, 100)
        };
        assert_eq!(part(&HeaderMap::new(), 100), Part::Whole);
        assert_eq!(p("bytes=0-9"), Part::Some(0, 10));
        assert_eq!(p("bytes=90-"), Part::Some(90, 100));
        assert_eq!(p("bytes=-5"), Part::Some(95, 100));
        assert_eq!(p("bytes=-500"), Part::Some(0, 100));
        assert_eq!(p("bytes=50-18446744073709551615"), Part::Some(50, 100));
        assert_eq!(p("bytes=100-"), Part::Outside);
        assert_eq!(p("bytes=-0"), Part::Outside);
        for odd in [
            "bytes=9-1",
            "bytes=0-1,5-6",
            "lines=1-2",
            "bytes=x-",
            "bytes=-",
        ] {
            assert_eq!(p(odd), Part::Whole, "{odd}");
        }
    }

    #[test]
    fn text_is_told_from_data() {
        assert!(is_text(b"") && is_text("é".as_bytes()));
        assert!(is_text(&"né".as_bytes()[..2]), "cut in a character");
        assert!(!is_text(b"a\0b") && !is_text(b"\xff\xfeab"));
    }
}
