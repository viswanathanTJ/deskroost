//! Random values and their stored forms.

use rand::{Rng, RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// No I, L, O or U, so a code survives being read aloud.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// SHA-256 of a secret. A plain hash is enough: every secret hashed here is random.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Digest32(pub [u8; 32]);

impl Digest32 {
    /// `purpose` keeps a value made for one use from being valid for another.
    pub fn of(purpose: &str, secret: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update(purpose.as_bytes());
        h.update([0]);
        h.update(secret);
        Self(h.finalize().into())
    }

    pub fn same(&self, other: &[u8]) -> bool {
        self.0.ct_eq(other).into()
    }
}

/// 256 random bits. Has no `Debug`, so it cannot reach a log by accident.
#[derive(Clone)]
pub(crate) struct Secret([u8; 32]);

impl Secret {
    pub fn random() -> Self {
        let mut b = [0; 32];
        OsRng.fill_bytes(&mut b);
        Self(b)
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.as_bytes();
        if s.len() != 64 {
            return None;
        }
        let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let mut b = [0; 32];
        for (out, pair) in b.iter_mut().zip(s.as_chunks::<2>().0) {
            *out = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(Self(b))
    }

    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    pub fn digest(&self, purpose: &str) -> Digest32 {
        Digest32::of(purpose, &self.0)
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn random_id() -> String {
    let mut b = [0; 8];
    OsRng.fill_bytes(&mut b);
    hex(&b)
}

/// `groups` groups of four characters, 20 bits each.
pub(crate) fn random_code(groups: usize) -> String {
    (0..groups)
        .map(|_| {
            (0..4)
                .map(|_| CODE_ALPHABET[OsRng.gen_range(0..32)] as char)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Undoes what a person may do to a code while typing it. `None` when it cannot be one.
pub(crate) fn normal_code(typed: &str, groups: usize) -> Option<String> {
    let plain: Vec<char> = typed
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .take(groups * 4 + 1)
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    let valid = plain.len() == groups * 4
        && plain
            .iter()
            .all(|c| c.is_ascii() && CODE_ALPHABET.contains(&(*c as u8)));
    valid.then(|| {
        plain
            .chunks(4)
            .map(|c| c.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("-")
    })
}

/// Text from a peer that is not approved yet ends up in a terminal and in the web page.
pub(crate) fn clean_label(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ' || (c.is_alphanumeric() && !c.is_ascii()))
        .take(64)
        .collect();
    let s = s.trim();
    if s.is_empty() { "unknown" } else { s }.to_owned()
}

/// A label the user typed. `None` when it would have to be changed to be a clean one.
pub(crate) fn checked_label(typed: &str) -> Option<String> {
    let s = typed.trim();
    (!s.is_empty() && clean_label(s) == s).then(|| s.to_owned())
}
