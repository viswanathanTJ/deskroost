//! Why a WebSocket is closed. The codes are part of what the web app and the agent see.

use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Close {
    /// The hub or the agent stops.
    GoingAway,
    /// Carries the matching code.
    Pending(String),
    WrongProtocol(String),
    Revoked,
    Replaced,
    SessionEnded,
    TooSlow,
    BadMessage(&'static str),
    TooMany(&'static str),
    /// The connection is already dead, nothing can be sent.
    Lost,
}

impl Close {
    pub const PENDING: u16 = 4001;
    pub const WRONG_PROTOCOL: u16 = 4002;
    pub const REVOKED: u16 = 4003;
    pub const REPLACED: u16 = 4004;

    pub fn code(&self) -> u16 {
        match self {
            Self::GoingAway | Self::Lost => 1001,
            Self::Pending(_) => Self::PENDING,
            Self::WrongProtocol(_) => Self::WRONG_PROTOCOL,
            Self::Revoked => Self::REVOKED,
            Self::Replaced => Self::REPLACED,
            Self::SessionEnded => 4005,
            Self::TooSlow => 4006,
            Self::BadMessage(_) => 4007,
            Self::TooMany(_) => 4008,
        }
    }

    pub fn reason(&self) -> Cow<'static, str> {
        match self {
            Self::GoingAway | Self::Lost => "going away".into(),
            Self::Pending(s) | Self::WrongProtocol(s) => s.clone().into(),
            Self::Revoked => "this PC was revoked".into(),
            Self::Replaced => "the same PC connected again".into(),
            Self::SessionEnded => "logged out".into(),
            Self::TooSlow => "too slow".into(),
            Self::BadMessage(s) | Self::TooMany(s) => (*s).into(),
        }
    }
}
