//! How much may be on its way to the viewer. The encoder waits when it is too much and skips what
//! it missed, so a slow connection gets fewer pictures and never old ones.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_PICTURES: usize = 12;
/// The hub cuts a stream that has more than 256 KiB waiting.
const MOST: f64 = 160.0 * 1024.0;
const LEAST: f64 = 4.0 * 1024.0;
const START: f64 = 64.0 * 1024.0;
/// Waiting in queues on the way, on top of the connection's own delay.
const QUEUE: Duration = Duration::from_millis(100);
/// The speed is judged over this time.
const PERIOD: Duration = Duration::from_secs(2);

pub(crate) struct Pace {
    seen: u64,
    waiting: VecDeque<(usize, Instant)>,
    window: f64,
    /// The shortest time from sending to seen.
    quickest: Duration,
    cut: Option<Instant>,
    full_since: Option<Instant>,
    period: Option<Period>,
}

struct Period {
    start: Instant,
    full: Duration,
    bytes: usize,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            seen: 0,
            waiting: VecDeque::new(),
            window: START,
            quickest: Duration::MAX,
            cut: None,
            full_since: None,
            period: None,
        }
    }
}

impl Pace {
    pub fn sent(&mut self, bytes: usize, now: Instant) {
        self.waiting.push_back((bytes, now));
        if !self.room() {
            self.full_since.get_or_insert(now);
        }
    }

    /// The viewer has `n` pictures since the last snapshot. Returns what the connection carries,
    /// in bytes per second, when it held the encoder back most of the time.
    pub fn saw(&mut self, n: u64, now: Instant) -> Option<f64> {
        let mut last = None;
        let mut bytes = 0;
        while self.seen < n {
            let Some((size, at)) = self.waiting.pop_front() else {
                break;
            };
            self.seen += 1;
            bytes += size;
            last = Some(at);
        }
        let at = last?;
        let took = now.duration_since(at);
        self.quickest = self.quickest.min(took);
        if took <= self.quickest + QUEUE {
            self.window = (self.window + bytes as f64 / 4.0).min(MOST);
        } else if self.cut.is_none_or(|cut| at > cut) {
            // Once per round trip: what was sent before the last cut says nothing new.
            self.window = (self.window * 0.7).max(LEAST);
            self.cut = Some(now);
        }
        let full = self.full_since.take().map(|f| now.duration_since(f));
        if !self.room() {
            self.full_since = Some(now);
        }
        let period = self.period.get_or_insert(Period {
            start: now,
            full: Duration::ZERO,
            bytes: 0,
        });
        let long = now.duration_since(period.start);
        period.full += full.unwrap_or_default().min(long);
        period.bytes += bytes;
        if long < PERIOD {
            return None;
        }
        let limit = (period.full * 10 > long * 6).then(|| period.bytes as f64 / long.as_secs_f64());
        self.period = None;
        limit
    }

    pub fn room(&self) -> bool {
        self.waiting.is_empty()
            || self.waiting.len() < MAX_PICTURES
                && (self.waiting.iter().map(|w| w.0).sum::<usize>() as f64) < self.window
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends pictures over a pretend connection. Returns how many per second, the delay of the
    /// last ones and the limit it found.
    fn over(bytes_per_second: f64, delay_ms: u64, picture: usize) -> (f64, Duration, Option<f64>) {
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        let mut p = Pace::default();
        let (mut free, mut arrive) = (0.0f64, VecDeque::new());
        let (mut sent, mut slow, mut worst) = (0u64, None, 0);
        for t in 0..10_000u64 {
            while arrive.front().is_some_and(|(at, _)| *at <= t) {
                let Some((at, from)) = arrive.pop_front() else {
                    break;
                };
                if t > 5_000 {
                    worst = worst.max(at - from);
                }
                slow = p.saw(sent - arrive.len() as u64, ms(t)).or(slow);
            }
            if t % 25 == 0 && p.room() {
                p.sent(picture, ms(t));
                sent += 1;
                free = free.max(t as f64) + picture as f64 / bytes_per_second * 1000.0;
                arrive.push_back((free as u64 + 2 * delay_ms, t));
            }
        }
        (sent as f64 / 10.0, Duration::from_millis(worst), slow)
    }

    #[test]
    fn a_good_connection_gets_every_picture() {
        let (rate, delay, slow) = over(5e6, 5, 20_000);
        assert!(
            rate > 39.0 && delay < Duration::from_millis(30) && slow.is_none(),
            "{rate} {delay:?} {slow:?}"
        );
        // Far away but fast.
        let (rate, _, slow) = over(5e6, 80, 10_000);
        assert!(rate > 30.0 && slow.is_none(), "{rate} {slow:?}");
    }

    #[test]
    fn a_slow_connection_stays_current() {
        let (rate, delay, _) = over(150e3, 60, 15_000);
        assert!(delay < Duration::from_millis(450), "{rate} {delay:?}");
        assert!(rate > 3.0, "{rate}");
        for speed in [40e3, 150e3] {
            let (_, _, found) = over(speed, 60, 15_000);
            let found = found.unwrap_or_default();
            assert!((found / speed - 1.0).abs() < 0.35, "{found} for {speed}");
        }
    }

    #[test]
    fn nonsense_from_a_viewer() {
        let mut p = Pace::default();
        p.sent(900_000, Instant::now());
        assert!(!p.room(), "one large picture is enough on its way");
        p.saw(u64::MAX, Instant::now());
        assert!(p.room());
        assert_eq!(p.seen, 1);
    }
}
