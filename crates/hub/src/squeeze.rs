//! Compresses the link between a PC and a hub elsewhere.
//!
//! Opening a terminal sends its whole history, and on a slow line with a long delay everything
//! else waits behind it. All messages of one direction share one dictionary, so small ones shrink
//! as well. Both ends must agree: the agent offers it with [`HEADER`], the hub repeats the header.
//! A browser asks for it with the WebSocket protocol [`BROWSER`], for what it receives only.

use bytes::{BufMut, Bytes, BytesMut};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

use crate::lanes::Wire;

pub(crate) const HEADER: &str = "x-deskroost-squeeze";
pub(crate) const VERSION: &str = "1";
pub(crate) const BROWSER: &str = "deskroost.deflate.1";

const TEXT: u8 = 0;
const BINARY: u8 = 1;
const ROOM: usize = 16 * 1024;

pub(crate) struct Packer(Compress);

impl Packer {
    pub fn new() -> Self {
        Self(Compress::new(Compression::new(5), false))
    }

    /// Text and terminal data become one kind of message. The rest stays as it is.
    pub fn pack(&mut self, wire: Wire) -> Wire {
        let (kind, data) = match &wire {
            Wire::Text(b) => (TEXT, b),
            Wire::Binary(b) => (BINARY, b),
            Wire::Ping | Wire::Close(_) => return wire,
        };
        let mut out = Vec::with_capacity(data.len() / 4 + 64);
        out.push(kind);
        self.write(data, &mut out);
        Wire::Binary(out.into())
    }

    /// Browsers unpack a stream without message borders, so kind and length go into the stream.
    pub fn pack_for_browser(&mut self, wire: Wire) -> Wire {
        let (kind, data) = match &wire {
            Wire::Text(b) => (TEXT, b),
            Wire::Binary(b) => (BINARY, b),
            Wire::Ping | Wire::Close(_) => return wire,
        };
        let mut all = BytesMut::with_capacity(data.len() + 5);
        all.put_u8(kind);
        all.put_u32(data.len() as u32);
        all.put_slice(data);
        let mut out = Vec::with_capacity(data.len() / 4 + 64);
        self.write(&all, &mut out);
        Wire::Binary(out.into())
    }

    fn write(&mut self, data: &[u8], out: &mut Vec<u8>) {
        let start = self.0.total_in();
        loop {
            let done = (self.0.total_in() - start) as usize;
            // Memory is the only thing that can fail here, and that aborts anyway.
            let _ = self.0.compress_vec(&data[done..], out, FlushCompress::Sync);
            let all = (self.0.total_in() - start) as usize == data.len();
            // Room left over means that everything was written out.
            if all && out.len() < out.capacity() {
                break;
            }
            out.reserve(ROOM);
        }
    }
}

pub(crate) struct Unpacker {
    stream: Decompress,
    /// A short message can unpack to a huge one.
    most: usize,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Unpacked {
    Text(Bytes),
    Binary(Bytes),
}

#[derive(Debug, thiserror::Error)]
#[error("unreadable compressed message")]
pub(crate) struct Unreadable;

impl Unpacker {
    pub fn new(most: usize) -> Self {
        Self {
            stream: Decompress::new(false),
            most,
        }
    }

    pub fn unpack(&mut self, message: &[u8]) -> Result<Unpacked, Unreadable> {
        let (kind, data) = message.split_first().ok_or(Unreadable)?;
        let mut out = BytesMut::new();
        let mut piece = [0; ROOM];
        let start = self.stream.total_in();
        loop {
            let read = (self.stream.total_in() - start) as usize;
            let before = self.stream.total_out();
            let status = self
                .stream
                .decompress(&data[read..], &mut piece, FlushDecompress::Sync)
                .map_err(|_| Unreadable)?;
            let got = (self.stream.total_out() - before) as usize;
            out.put_slice(&piece[..got]);
            if out.len() > self.most || status == Status::StreamEnd {
                return Err(Unreadable);
            }
            if got < piece.len() {
                let read = (self.stream.total_in() - start) as usize;
                if read == data.len() {
                    break;
                }
                if got == 0 {
                    return Err(Unreadable);
                }
            }
        }
        match *kind {
            TEXT => Ok(Unpacked::Text(out.freeze())),
            BINARY => Ok(Unpacked::Binary(out.freeze())),
            _ => Err(Unreadable),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use rand::RngCore;

    fn raw(w: Wire) -> Bytes {
        match w {
            Wire::Binary(b) => b,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn messages_of_every_size_come_back() {
        let (mut p, mut u) = (Packer::new(), Unpacker::new(1 << 20));
        let mut noise = vec![0; 300_000];
        rand::thread_rng().fill_bytes(&mut noise);
        let line = b"\x1b[38;5;12mfn\x1b[0m main() { println!(); }\r\n".repeat(9000);
        let sizes = [
            0, 1, 63, 64, 65, 4095, 16383, 16384, 16385, 32768, 65536, 300_000,
        ];
        for data in [&noise, &line] {
            for n in sizes {
                let b = Bytes::copy_from_slice(&data[..n]);
                let back = u.unpack(&raw(p.pack(Wire::Binary(b.clone())))).unwrap();
                assert!(back == Unpacked::Binary(b), "{n}");
            }
        }
        let text = Bytes::from_static(b"{\"a\":1}");
        let back = u.unpack(&raw(p.pack(Wire::Text(text.clone())))).unwrap();
        assert_eq!(back, Unpacked::Text(text));
        assert_eq!(p.pack(Wire::Ping), Wire::Ping);
    }

    #[test]
    fn a_browser_finds_the_borders_in_the_stream() {
        let mut p = Packer::new();
        let mut u = Decompress::new(false);
        let mut all = Vec::with_capacity(1 << 20);
        for wire in [
            Wire::Text("{}".into()),
            Wire::Binary(vec![7; 70_000].into()),
        ] {
            let packed = raw(p.pack_for_browser(wire));
            u.decompress_vec(&packed, &mut all, FlushDecompress::Sync)
                .unwrap();
        }
        assert_eq!(all[..7], *b"\0\0\0\0\x02{}");
        assert_eq!(all[7..12], [1, 0, 1, 0x11, 0x70]);
        assert_eq!(all.len(), 12 + 70_000);
    }

    #[test]
    fn a_repeated_message_costs_almost_nothing() {
        let mut p = Packer::new();
        let sample: String = (0..40)
            .map(|i| format!("{{\"cpu\":{i},\"x\":{}}}", i * 7919))
            .collect();
        let mut send = || raw(p.pack(Wire::Text(sample.clone().into()))).len();
        let (first, second) = (send(), send());
        assert!(second < 40 && second < first / 5, "{first} {second}");
    }

    /// `cargo test --release -p deskroost-hub squeeze -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn speed() {
        let source = include_bytes!("squeeze.rs").repeat(400);
        let mut noise = vec![0; 8 << 20];
        rand::thread_rng().fill_bytes(&mut noise);
        for (name, data) in [("text", &source), ("noise", &noise)] {
            let (mut p, mut small) = (Packer::new(), 0);
            let start = std::time::Instant::now();
            for piece in data.chunks(32 << 10) {
                small += raw(p.pack(Wire::Binary(Bytes::copy_from_slice(piece)))).len();
            }
            let speed = data.len() as f64 / 1e6 / start.elapsed().as_secs_f64();
            println!("{name}: {speed:.0} MB/s, {} to {small}", data.len());
        }
    }

    #[test]
    fn bad_and_huge_messages_are_refused() {
        let bomb = raw(Packer::new().pack(Wire::Binary(vec![0; 100_000].into())));
        assert!(bomb.len() < 1000);
        assert!(Unpacker::new(99_999).unpack(&bomb).is_err());
        assert!(Unpacker::new(100_000).unpack(&bomb).is_ok());
        for bad in [&b""[..], &[1, 0xff, 0xff, 0xff], &[7, 0, 0, 0, 0xff, 0xff]] {
            assert!(Unpacker::new(1000).unpack(bad).is_err(), "{bad:?}");
        }
    }
}
