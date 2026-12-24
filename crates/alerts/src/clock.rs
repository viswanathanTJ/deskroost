use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use deskroost_proto::Millis;
use time::{OffsetDateTime, UtcOffset};

use crate::model::{DAY, MINUTE};

/// Time and time zone of the hub PC. Tests bring their own.
#[derive(Clone)]
pub(crate) struct Clock {
    now: Arc<dyn Fn() -> Millis + Send + Sync>,
    offset_seconds: fn(Millis) -> i32,
}

impl Clock {
    pub fn system() -> Self {
        Self {
            now: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as Millis)
            }),
            offset_seconds: local_offset,
        }
    }
    #[cfg(test)]
    pub fn fake(now: Arc<std::sync::atomic::AtomicI64>) -> Self {
        Self {
            now: Arc::new(move || now.load(std::sync::atomic::Ordering::SeqCst)),
            offset_seconds: |_| 0,
        }
    }

    pub fn now(&self) -> Millis {
        (self.now)()
    }
    pub fn local(&self, at: Millis) -> OffsetDateTime {
        let utc = OffsetDateTime::from_unix_timestamp(at.div_euclid(1000))
            .unwrap_or(OffsetDateTime::UNIX_EPOCH);
        let offset = UtcOffset::from_whole_seconds((self.offset_seconds)(at));
        utc.to_offset(offset.unwrap_or(UtcOffset::UTC))
    }
    /// Minutes after midnight.
    pub fn minute(&self, at: Millis) -> u16 {
        let t = self.local(at);
        u16::from(t.hour()) * 60 + u16::from(t.minute())
    }
    /// `14:20`, with the day when it is not within a day of now.
    pub fn moment(&self, at: Millis) -> String {
        let t = self.local(at);
        let time = format!("{:02}:{:02}", t.hour(), t.minute());
        if (at - self.now()).abs() < DAY {
            return time;
        }
        let day = &t.weekday().to_string()[..3];
        format!("{day} {} {} {time}", t.day(), &t.month().to_string()[..3])
    }
    /// The next 07:00 that is on another day.
    pub fn tomorrow_morning(&self) -> Millis {
        let now = self.now();
        let today = now - Millis::from(self.minute(now)) * MINUTE;
        today - today.rem_euclid(MINUTE) + DAY + 7 * 60 * MINUTE
    }
}

fn local_offset(at: Millis) -> i32 {
    let seconds = at.div_euclid(1000) as libc::time_t;
    // SAFETY: tm is plain data, and both pointers are valid for the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i32
    }
}
