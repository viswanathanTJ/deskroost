//! The picture as video, made by GStreamer in a process of its own: a driver that crashes takes
//! only the picture along.

use std::{os::fd::AsRawFd, process::Stdio, sync::Arc};

use bytes::Bytes;
use serde::Deserialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, BufReader},
    process::{Child, Command},
    sync::{Notify, mpsc},
};

use crate::Screen;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Quality {
    Sharp,
    Normal,
    /// For a phone on mobile data.
    Light,
}

impl Quality {
    pub fn kbit(self) -> f64 {
        match self {
            Self::Sharp => 16_000.0,
            Self::Normal => 6_000.0,
            Self::Light => 1_500.0,
        }
    }
}

pub(crate) struct Picture {
    pub key: bool,
    pub data: Bytes,
}

struct Kind {
    name: &'static str,
    /// Uses the graphics chip.
    chip: bool,
    vp8: bool,
    options: fn(kbit: u32) -> String,
}
/// Best first.
const KINDS: &[Kind] = &[
    Kind {
        name: "vah264lpenc",
        chip: true,
        vp8: false,
        options: va,
    },
    Kind {
        name: "vah264enc",
        chip: true,
        vp8: false,
        options: va,
    },
    Kind {
        name: "nvh264enc",
        chip: false,
        vp8: false,
        options: |k| {
            format!(
                "bitrate={k} gop-size=1000 zerolatency=true bframes=0 rc-mode=cbr-ld-hq preset=low-latency-hq"
            )
        },
    },
    Kind {
        name: "x264enc",
        chip: false,
        vp8: false,
        options: |k| {
            format!(
                "bitrate={k} key-int-max=1000 tune=zerolatency speed-preset=superfast bframes=0"
            )
        },
    },
    Kind {
        name: "openh264enc",
        chip: false,
        vp8: false,
        options: |k| {
            format!(
                "bitrate={} gop-size=1000 complexity=low rate-control=bitrate usage-type=screen",
                k * 1000
            )
        },
    },
    Kind {
        name: "vp8enc",
        chip: false,
        vp8: true,
        options: |k| {
            format!(
                "target-bitrate={} keyframe-max-dist=1000 deadline=1 cpu-used=8 threads=4 lag-in-frames=0 error-resilient=1",
                k * 1000
            )
        },
    },
];
fn va(kbit: u32) -> String {
    format!("bitrate={kbit} key-int-max=1000 target-usage=6 ref-frames=1 b-frames=0")
}

pub(crate) struct Encoder {
    pub index: usize,
    pictures: mpsc::Receiver<Picture>,
    wanted: Arc<Notify>,
    asked: bool,
    _child: Child,
}

impl Encoder {
    /// The first one from `from` on that this PC has.
    pub fn start(
        node: u32,
        screen: &Screen,
        quality: Quality,
        kbit: f64,
        from: usize,
    ) -> anyhow::Result<Self> {
        let index = (from..KINDS.len())
            .find(|i| installed(KINDS[*i].name))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no working video encoder. GStreamer with openh264, x264 or vp8 is needed"
                )
            })?;
        let kind = &KINDS[index];
        let args = pipeline(kind, node, screen, quality, kbit);
        tracing::debug!(args, "encoder starts");
        let mut child = Command::new("gst-launch-1.0")
            .args(args.split_whitespace())
            .env("XDG_RUNTIME_DIR", crate::desktop::runtime_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let Some(out) = child.stdout.take() else {
            anyhow::bail!("the encoder has no output");
        };
        // Pictures that wait in the pipe get old. The smallest pipe makes the encoder wait instead.
        // Refused at worst, and then only the delay on a slow connection is longer.
        unsafe { libc::fcntl(out.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
        let wanted = Arc::new(Notify::new());
        let asked = wanted.clone();
        let (send, pictures) = mpsc::channel(1);
        let vp8 = kind.vp8;
        tokio::spawn(async move {
            let mut out = BufReader::new(out);
            loop {
                asked.notified().await;
                let Ok(Some(data)) = packet(&mut out).await else {
                    break;
                };
                let key = if vp8 {
                    data.first().is_some_and(|b| b & 1 == 0)
                } else {
                    nal(&data, 5).is_some()
                };
                if send.send(Picture { key, data }).await.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            index,
            pictures,
            wanted,
            asked: false,
            _child: child,
        })
    }

    /// Safe to drop and call again. Nothing is read before it is called.
    pub async fn next(&mut self) -> Option<Picture> {
        if !self.asked {
            self.asked = true;
            self.wanted.notify_one();
        }
        let picture = self.pictures.recv().await;
        self.asked = false;
        picture
    }

    pub fn name(&self) -> &'static str {
        KINDS[self.index].name
    }

    /// As browsers write it, such as `avc1.42c028`.
    pub fn codec(&self, key: &[u8]) -> String {
        match nal(key, 7).and_then(|at| key.get(at + 1..at + 4)) {
            _ if KINDS[self.index].vp8 => "vp8".into(),
            Some(p) => format!("avc1.{:02x}{:02x}{:02x}", p[0], p[1], p[2]),
            None => "avc1.42e028".into(),
        }
    }
}

fn installed(element: &str) -> bool {
    std::process::Command::new("gst-inspect-1.0")
        .args(["--exists", element])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// GNOME itself keeps to the rate. Dropping pictures here would lose the last one before a pause.
fn pipeline(kind: &Kind, node: u32, screen: &Screen, quality: Quality, kbit: f64) -> String {
    let (fps, widest) = match quality {
        Quality::Sharp => (if kind.chip { 60 } else { 40 }, 3840),
        Quality::Normal => (40, 1920),
        Quality::Light => (20, 1280),
    };
    let (w, h) = fit(screen.width, screen.height, widest);
    let options = (kind.options)(kbit as u32);
    let convert = if kind.chip {
        format!("vapostproc ! video/x-raw(memory:VAMemory),format=NV12,width={w},height={h}")
    } else {
        format!("videoconvertscale ! video/x-raw,format=I420,width={w},height={h}")
    };
    let stream = if kind.vp8 {
        String::new()
    } else {
        " ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au"
            .into()
    };
    format!(
        "-q pipewiresrc path={node} do-timestamp=true keepalive-time=250 ! video/x-raw(ANY),max-framerate={fps}/1 \
         ! queue leaky=downstream max-size-buffers=1 ! {convert} ! {} {options}{stream} ! gdppay ! fdsink fd=1 sync=false",
        kind.name
    )
}

/// Encoders want even numbers.
fn fit(w: u32, h: u32, widest: u32) -> (u32, u32) {
    let by = f64::from(widest.min(w)) / f64::from(w.max(1));
    let even = |v: u32| ((f64::from(v) * by / 2.0).round() as u32 * 2).max(2);
    (even(w), even(h))
}

const HEADER: usize = 62;
const MAX_PICTURE: usize = 8 << 20;
/// The next picture. GStreamer's `gdppay` puts 62 bytes before each: the type at 4, the length
/// at 6. Other types tell about the stream and are passed over.
async fn packet(from: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Option<Bytes>> {
    loop {
        let mut head = [0; HEADER];
        if from.read_exact(&mut head).await.is_err() {
            return Ok(None);
        }
        let kind = u16::from_be_bytes([head[4], head[5]]);
        let len = u32::from_be_bytes([head[6], head[7], head[8], head[9]]) as usize;
        if len > MAX_PICTURE {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        let mut data = vec![0; len];
        from.read_exact(&mut data).await?;
        if kind == 1 && len > 0 {
            return Ok(Some(data.into()));
        }
    }
}

/// Where the first unit of this type starts.
fn nal(data: &[u8], kind: u8) -> Option<usize> {
    data.windows(4)
        .position(|w| w[..3] == [0, 0, 1] && w[3] & 31 == kind)
        .map(|at| at + 3)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(fit(1920, 1200, 1280), (1280, 800));
        assert_eq!(fit(1366, 768, 1920), (1366, 768));
        assert_eq!(fit(3440, 1440, 1920), (1920, 804));
    }

    #[tokio::test]
    async fn packets() {
        let one = |kind: u16, body: &[u8]| {
            let mut b = vec![0; HEADER];
            b[4..6].copy_from_slice(&kind.to_be_bytes());
            b[6..10].copy_from_slice(&(body.len() as u32).to_be_bytes());
            [b, body.to_vec()].concat()
        };
        let all = [
            one(2, b"caps"),
            one(1, b"\0\0\0\x01\x67\x42\xc0\x28\0\0\x01\x65"),
            one(1, b"\0\0\x01\x41"),
        ]
        .concat();
        let mut r = &all[..];
        let first = packet(&mut r).await.unwrap().unwrap();
        assert_eq!((nal(&first, 7), nal(&first, 5)), (Some(4), Some(11)));
        assert_eq!(nal(&packet(&mut r).await.unwrap().unwrap(), 5), None);
        assert!(packet(&mut r).await.unwrap().is_none());
    }
}
