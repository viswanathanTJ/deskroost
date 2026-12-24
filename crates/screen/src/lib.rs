//! The desktop of this PC, seen and controlled from a browser.
//!
//! It travels like a terminal: a viewer opens the "pane" `screen:` or `screen:NAME`. The
//! snapshot is a [`About`] and a key frame, the output is a row of [`part`]s. Lost output is
//! repaired as for terminals, by a new snapshot.

mod desktop;
mod encode;
mod pace;

use std::time::{Duration, Instant};

use bytes::{BufMut, Bytes, BytesMut};
use deskroost_proto::{ApiError, PaneEvent, PaneId, PaneInput, PaneStream};
use desktop::{Desktop, Happened};
use encode::{Encoder, Picture, Quality};
use pace::Pace;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

const NAME: &str = "screen:";
const LEAST_KBIT: f64 = 250.0;
const MAX_CLIPBOARD: usize = 1 << 20;
const FIRST_PICTURE: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Screen {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Serialize)]
struct About<'a> {
    codec: &'a str,
    encoder: &'a str,
    screen: &'a str,
    screens: &'a [Screen],
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum Said {
    /// 0 to 1 across the picture.
    Move {
        x: f64,
        y: f64,
    },
    /// As in a browser: 0 left, 1 middle, 2 right, 3 back, 4 forward.
    Button {
        button: u8,
        down: bool,
    },
    Wheel {
        x: f64,
        y: f64,
    },
    /// Linux key code.
    Key {
        code: u32,
        down: bool,
    },
    /// Typed on a phone, where there are no key codes.
    Text {
        text: String,
    },
    /// The viewer copied this.
    Clip {
        text: String,
    },
    /// Pictures drawn since the last snapshot.
    Seen {
        n: u64,
    },
    Quality {
        to: Quality,
    },
}

pub fn is_screen(pane: &PaneId) -> bool {
    pane.0.starts_with(NAME)
}

pub async fn open(pane: &PaneId) -> Result<PaneStream, ApiError> {
    let wanted = pane.0.strip_prefix(NAME).unwrap_or_default().to_owned();
    let desktop = Desktop::open(&wanted).await.map_err(|e| {
        tracing::warn!("the desktop cannot be shown: {e:#}");
        ApiError::Unavailable(e.to_string())
    })?;
    let (events, out) = mpsc::channel(2);
    let (input, said) = mpsc::channel(256);
    tokio::spawn(async move {
        tracing::info!(screen = desktop.screen.id, "the desktop is being watched");
        if let Err(e) = show(desktop, &events, said).await {
            tracing::warn!("the desktop is no longer shown: {e:#}");
        }
        let _ = events.send(PaneEvent::Closed).await;
        tracing::info!("the desktop is no longer watched");
    });
    Ok(PaneStream { events: out, input })
}

const DELTA: u8 = 0;
const KEY: u8 = 1;
const CLIPBOARD: u8 = 2;
/// Length (u32, big endian), kind, body. Output may be cut and joined on its way.
fn part(kind: u8, body: &[u8]) -> Bytes {
    let mut b = BytesMut::with_capacity(body.len() + 5);
    b.put_u32(body.len() as u32);
    b.put_u8(kind);
    b.put_slice(body);
    b.freeze()
}

async fn show(
    mut desktop: Desktop,
    events: &mpsc::Sender<PaneEvent>,
    mut said: mpsc::Receiver<PaneInput>,
) -> anyhow::Result<()> {
    let mut quality = Quality::Normal;
    let mut first_encoder = 0;
    let mut kbit = quality.kbit();
    loop {
        let mut encoder =
            Encoder::start(desktop.node, &desktop.screen, quality, kbit, first_encoder)?;
        let mut pace = Pace::default();
        let mut shown = false;
        let late = tokio::time::sleep(FIRST_PICTURE);
        tokio::pin!(late);
        loop {
            tokio::select! {
                biased;
                input = said.recv() => match input {
                    None => return Ok(()),
                    Some(PaneInput::Resync) => break,
                    Some(PaneInput::Bytes(raw)) => {
                        // One bad message is no reason to end the picture.
                        let Ok(all) = serde_json::from_slice::<Vec<Said>>(&raw) else { continue };
                        let mut again = false;
                        for one in all {
                            match one {
                                Said::Seen { n } => {
                                if let Some(speed) = pace.saw(n, Instant::now()) {
                                    // Some room is left, so that the pictures come in time.
                                    let new = (speed * 8.0 * 0.6 / 1000.0).max(LEAST_KBIT);
                                    if new < kbit * 0.8 {
                                        tracing::info!(kbit = new as u32, "slow connection, less data from now on");
                                        kbit = new;
                                        again = true;
                                    }
                                }
                            }
                            Said::Quality { to } => {
                                    if to != quality {
                                        again = true;
                                        kbit = to.kbit();
                                    }
                                    quality = to;
                                }
                                other => desktop.act(other).await?,
                            }
                        }
                        if again { break }
                    }
                    Some(PaneInput::Paste { .. } | PaneInput::Size(_)) => {}
                },
                what = desktop.next() => match what? {
                    Happened::Copied(text) if text.len() <= MAX_CLIPBOARD => {
                        if shown && events.send(PaneEvent::Output(part(CLIPBOARD, text.as_bytes()))).await.is_err() {
                            return Ok(());
                        }
                    }
                    Happened::Copied(_) => {}
                },
                picture = encoder.next(), if pace.room() => {
                    let Some(Picture { key, data }) = picture else {
                        if shown {
                            // The screen changed its size, or the driver gave up.
                            break;
                        }
                        first_encoder = encoder.index + 1;
                        break;
                    };
                    let event = if shown {
                        let b = part(if key { KEY } else { DELTA }, &data);
                        pace.sent(b.len(), Instant::now());
                        PaneEvent::Output(b)
                    } else if key {
                        shown = true;
                        let about = serde_json::to_vec(&About {
                            codec: &encoder.codec(&data),
                            encoder: encoder.name(),
                            screen: &desktop.screen.id,
                            screens: &desktop.screens,
                        })?;
                        let mut b = BytesMut::from(&part(CLIPBOARD, &about)[..]);
                        b.put_slice(&part(KEY, &data));
                        let (cols, rows) = (desktop.screen.width as u16, desktop.screen.height as u16);
                        PaneEvent::Snapshot { cols, rows, data: b.freeze() }
                    } else {
                        continue;
                    };
                    if events.send(event).await.is_err() {
                        return Ok(());
                    }
                }
                () = &mut late, if !shown => {
                    first_encoder = encoder.index + 1;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn viewer_messages() {
        let raw = br#"[{"t":"move","x":0.5,"y":1},{"t":"key","code":30,"down":true},{"t":"quality","to":"light"}]"#;
        let all: Vec<Said> = serde_json::from_slice(raw).unwrap();
        assert_eq!(all[0], Said::Move { x: 0.5, y: 1.0 });
        assert_eq!(all[2], Said::Quality { to: Quality::Light });
    }
}
