//! Web Push: notifications on a phone or PC while DeskRoost is closed there. The browser's own push
//! service carries them. It sees when a message is sent and how long it is, never what it says:
//! the text is encrypted for the one browser (RFC 8291), and signed so that only this hub can
//! write to it (RFC 8292).

use std::io::Write;

use anyhow::{Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use deskroost_proto::Millis;
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::hkdf::{HKDF_SHA256, KeyType, Prk, Salt};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::model::Secret;
use crate::services::{Failure, Services};
use crate::text::Message;

/// A browser that asked for messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Device {
    /// Made from the address, which itself stays secret.
    pub id: String,
    pub name: String,
    pub endpoint: Secret,
    pub key: String,
    pub auth: Secret,
    /// The last message it has got.
    pub last: i64,
    pub tries: u32,
    pub next_at: Millis,
    pub failed: Option<String>,
}

/// What a browser hands over.
#[derive(Deserialize)]
pub(crate) struct Subscription {
    pub endpoint: String,
    pub key: String,
    pub auth: String,
    pub name: String,
}

pub(crate) enum Sent {
    Done,
    /// The browser has withdrawn its permission or is gone.
    Gone,
    Failed(Failure),
}

const LONGEST: usize = 2400;
/// Seconds the push service keeps a message for a phone without a connection.
const KEEP: u32 = 6 * 3600;

pub(crate) fn new_key() -> Result<Secret> {
    let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        .map_err(|_| anyhow!("cannot make a key for notifications"))?;
    Ok(Secret(BASE64.encode(key)))
}
fn read_key(key: &Secret) -> Result<EcdsaKeyPair> {
    let bytes = BASE64.decode(&key.0)?;
    EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &bytes,
        &SystemRandom::new(),
    )
    .map_err(|_| anyhow!("the saved key for notifications is broken"))
}
/// Browsers tie their permission to it.
pub(crate) fn public_key(key: &Secret) -> Result<String> {
    Ok(BASE64.encode(read_key(key)?.public_key()))
}

struct Len(usize);
impl KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}
fn derive<const N: usize>(from: &Prk, info: &[&[u8]]) -> Result<[u8; N]> {
    let mut out = [0; N];
    from.expand(info, Len(N))
        .and_then(|k| k.fill(&mut out))
        .map_err(|_| anyhow!("cannot derive a key"))?;
    Ok(out)
}

/// One `aes128gcm` record that only the browser with this key can read.
pub(crate) fn encrypt(text: &[u8], browser: &[u8], auth: &[u8]) -> Result<Vec<u8>> {
    let broken = |_| anyhow!("cannot encrypt for this browser");
    let random = SystemRandom::new();
    let own = EphemeralPrivateKey::generate(&ECDH_P256, &random).map_err(broken)?;
    let public = own.compute_public_key().map_err(broken)?;
    let public = public.as_ref();
    let shared = UnparsedPublicKey::new(&ECDH_P256, browser);
    let first = agree_ephemeral(own, &shared, |secret| {
        Salt::new(HKDF_SHA256, auth).extract(secret)
    })
    .map_err(broken)?;
    let input: [u8; 32] = derive(&first, &[b"WebPush: info\0", browser, public])?;
    let mut salt = [0; 16];
    random.fill(&mut salt).map_err(broken)?;
    let second = Salt::new(HKDF_SHA256, &salt).extract(&input);
    let key: [u8; 16] = derive(&second, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(&second, &[b"Content-Encoding: nonce\0"])?;

    let mut sealed = text.to_vec();
    // Marks the last record.
    sealed.push(2);
    LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).map_err(broken)?)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::empty(),
            &mut sealed,
        )
        .map_err(broken)?;
    let mut out = salt.to_vec();
    out.extend(4096_u32.to_be_bytes());
    out.push(public.len() as u8);
    out.extend(public);
    out.extend(sealed);
    Ok(out)
}

fn signed(key: &EcdsaKeyPair, host: &str, now: Millis) -> Result<String> {
    let head = json!({"typ": "JWT", "alg": "ES256"});
    // Push services want a contact. Whose hub this is, is none of their business.
    let body = json!({
        "aud": host, "exp": now / 1000 + 12 * 3600, "sub": "mailto:deskroost@deskroost.invalid",
    });
    let text = format!(
        "{}.{}",
        BASE64.encode(head.to_string()),
        BASE64.encode(body.to_string())
    );
    let sign = key
        .sign(&SystemRandom::new(), text.as_bytes())
        .map_err(|_| anyhow!("cannot sign"))?;
    Ok(format!("{text}.{}", BASE64.encode(sign)))
}

fn payload(id: i64, m: &Message) -> String {
    let mut body = m.lines.join("\n");
    if body.len() > LONGEST {
        let cut = (0..=LONGEST).rev().find(|i| body.is_char_boundary(*i));
        body.truncate(cut.unwrap_or(0));
        body.push('…');
    }
    json!({"id": id, "title": m.title, "body": body, "rule": m.rule, "pc": m.pc, "pane": m.pane})
        .to_string()
}

impl Services {
    pub fn read_subscription(&self, s: Subscription, last: i64) -> Result<Device, String> {
        let (endpoint, _) = self.read_url(&s.endpoint)?;
        let is = |text: &str, len: usize| BASE64.decode(text).is_ok_and(|b| b.len() == len);
        if !is(&s.key, 65) || !is(&s.auth, 16) {
            return Err("This browser gave no usable key for notifications.".into());
        }
        let id = BASE64.encode(&Sha256::digest(endpoint.as_bytes())[..12]);
        Ok(Device {
            id,
            name: crate::text::clean(&s.name),
            endpoint: Secret(endpoint),
            key: s.key,
            auth: Secret(s.auth),
            last,
            tries: 0,
            next_at: 0,
            failed: None,
        })
    }

    pub async fn push(&self, key: &Secret, d: &Device, id: i64, m: &Message, now: Millis) -> Sent {
        match self.try_push(key, d, id, m, now).await {
            Ok(sent) => sent,
            Err(e) => {
                tracing::error!("a notification could not be made: {e:#}");
                Sent::Failed(Failure::Never(
                    "The notification could not be made. See the log of the hub.".into(),
                ))
            }
        }
    }

    async fn try_push(
        &self,
        key: &Secret,
        d: &Device,
        id: i64,
        m: &Message,
        now: Millis,
    ) -> Result<Sent> {
        let key = read_key(key)?;
        let (url, host) = self.read_url(&d.endpoint.0).map_err(|e| anyhow!(e))?;
        let body = encrypt(
            payload(id, m).as_bytes(),
            &BASE64.decode(&d.key)?,
            &BASE64.decode(&d.auth.0)?,
        )?;
        // curl takes its settings from standard input, so the encrypted bytes go through a file.
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(&body)?;
        let path = file
            .path()
            .to_str()
            .ok_or_else(|| anyhow!("odd temp folder"))?;
        let public = BASE64.encode(key.public_key());
        let token = signed(&key, &host, now)?;
        let answer = self
            .web(&url, self.max_time)
            .header("Authorization", &format!("vapid t={token}, k={public}"))
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", &KEEP.to_string())
            .header("Urgency", "high")
            .set("data-binary", &format!("@{path}"))
            .run()
            .await;
        Ok(match answer {
            Ok(a) if matches!(a.status, 404 | 410) => Sent::Gone,
            answer => match crate::services::judge_push(answer) {
                Ok(()) => Sent::Done,
                Err(why) => Sent::Failed(why),
            },
        })
    }
}
