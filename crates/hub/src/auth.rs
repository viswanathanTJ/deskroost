//! Password hashing and the limits on guessing.

use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::Arc,
};

use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use deskroost_proto::Millis;
use tokio::sync::Semaphore;

use crate::{HubError, Tuning, web::Client};

pub(crate) const MIN_PASSWORD: usize = 12;

/// Each hash needs about 19 MB, so only a few run at once and only a few may wait.
pub(crate) struct Hasher {
    running: Arc<Semaphore>,
    queue: Arc<Semaphore>,
}

impl Hasher {
    pub fn new() -> Self {
        Self {
            running: Arc::new(Semaphore::new(2)),
            queue: Arc::new(Semaphore::new(10)),
        }
    }

    pub async fn hash(&self, password: String) -> Result<String, HubError> {
        self.run(move || {
            Argon2::default()
                .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
                .map(|h| h.to_string())
                .map_err(|_| HubError::Internal)
        })
        .await?
    }

    pub async fn verify(&self, password: String, phc: String) -> Result<bool, HubError> {
        self.run(move || {
            let hash = PasswordHash::new(&phc).map_err(|_| HubError::Internal)?;
            Ok(Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok())
        })
        .await?
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, HubError> {
        let queued = self
            .queue
            .clone()
            .try_acquire_owned()
            .map_err(|_| HubError::Busy)?;
        let running = self
            .running
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| HubError::Internal)?;
        // The permits move into the thread: a caller that hangs up must not free its slot early.
        tokio::task::spawn_blocking(move || {
            let _held = (queued, running);
            f()
        })
        .await
        .map_err(|_| HubError::Internal)
    }
}

/// Tokens refill all the time, so nobody is ever locked out for good.
#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Millis,
}

impl Bucket {
    fn refill(&mut self, burst: f64, every: Millis, now: Millis) {
        let gained = (now - self.at).max(0) as f64 / every as f64;
        self.tokens = (self.tokens + gained).min(burst);
        self.at = now;
    }

    fn take(&mut self, every: Millis) -> Result<(), RetryAfter> {
        if self.tokens < 1.0 {
            let wait = (1.0 - self.tokens) * every as f64 / 1000.0;
            return Err(RetryAfter(wait.ceil() as u64));
        }
        self.tokens -= 1.0;
        Ok(())
    }
}

/// Seconds.
#[derive(Debug)]
pub(crate) struct RetryAfter(pub u64);

/// Guesses are limited per address and in total. Addresses that have logged in before do not
/// share the total, so an attacker elsewhere cannot use up the owner's tries.
pub(crate) struct Limiter {
    each: HashMap<String, Bucket>,
    strangers: Bucket,
    known: HashSet<String>,
    /// Its own, so that wrong codes and wrong passwords do not lock each other out.
    approvals: Bucket,
    t: Arc<Tuning>,
}

const MAX_TRACKED: usize = 1024;

impl Limiter {
    pub fn new(known: Vec<String>, t: Arc<Tuning>, now: Millis) -> Self {
        Self {
            each: HashMap::new(),
            strangers: Bucket {
                tokens: t.total_burst,
                at: now,
            },
            known: known.into_iter().collect(),
            approvals: Bucket {
                tokens: t.address_burst,
                at: now,
            },
            t,
        }
    }

    pub fn take(&mut self, address: &str, now: Millis) -> Result<(), RetryAfter> {
        let (burst, every) = (self.t.address_burst, self.t.address_refill);
        if self.each.len() >= MAX_TRACKED && !self.each.contains_key(address) {
            for b in self.each.values_mut() {
                b.refill(burst, every, now);
            }
            self.each.retain(|_, b| b.tokens < burst);
            if self.each.len() >= MAX_TRACKED {
                // Forgetting the least guilty one frees a try at most; the total still holds.
                let least = self
                    .each
                    .iter()
                    .max_by(|a, b| a.1.tokens.total_cmp(&b.1.tokens))
                    .map(|(k, _)| k.clone());
                least.map(|k| self.each.remove(&k));
            }
        }
        let own = self.each.entry(address.to_owned()).or_insert(Bucket {
            tokens: burst,
            at: now,
        });
        own.refill(burst, every, now);
        own.take(every)?;
        let this_pc = address == Client::ThisUser.to_string();
        if !this_pc && !self.known.contains(address) {
            self.strangers
                .refill(self.t.total_burst, self.t.total_refill, now);
            self.strangers.take(self.t.total_refill)?;
        }
        Ok(())
    }

    pub fn succeeded(&mut self, address: &str, known: Vec<String>) {
        self.each.remove(address);
        self.known = known.into_iter().collect();
    }

    /// Taken before the code is checked, so that many at once cannot get around the limit.
    pub fn take_approval(&mut self, now: Millis) -> Result<(), RetryAfter> {
        let (burst, every) = (self.t.address_burst, self.t.address_refill);
        self.approvals.refill(burst, every, now);
        self.approvals.take(every)
    }

    /// Gives the try back: only wrong codes count.
    pub fn approved(&mut self) {
        self.approvals.tokens += 1.0;
    }
}

/// A public IPv6 peer owns a whole /64, so that counts as one address. Private ranges do not work
/// like that: all Tailscale peers share one /64.
pub(crate) fn address_key(client: Client) -> String {
    match client {
        Client::Address(IpAddr::V6(v6)) if !v6.is_loopback() && !v6.is_unique_local() => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        client => client.to_string(),
    }
}
