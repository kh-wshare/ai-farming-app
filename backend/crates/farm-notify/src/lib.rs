//! Notifications to farmers (FR-12).
//!
//! The engine depends only on [`Notifier`]. [`Router`] is the real one: it picks the channels
//! (FCM push, and SMS when the app has not synced for 6 hours, the alert is severe or there is no
//! push token), applies the per-farmer rate limit and records what was sent. [`LogNotifier`]
//! only logs, for tests.

mod push;
mod router;
mod sms;

use std::{future::Future, pin::Pin};

use anyhow::Result;
use uuid::Uuid;

pub use push::{Fcm, LogPush, PushOutcome, PushSender, push_sender};
pub use router::{Delivery, Limits, Plan, Router, plan};
pub use sms::{LogSms, SmsOutcome, SmsSender, Twilio, sms_sender};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Advice and routine news: rate-limited, SMS only as a fallback.
    Normal,
    /// Needs the farmer now (a valve that does not answer, severe weather): always sent, and
    /// by SMS too.
    Severe,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Severe => "severe",
        }
    }
}

/// What a notification is about: the app's Alerts list groups by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A decision for one of the farmer's fields; it is in their feed too.
    Advice,
    /// A valve that did not answer a command.
    Valve,
    /// Severe weather coming to the farmer's field (UC-4); it is in their feed too.
    Weather,
    /// A pest reported on the farmer's crop nearby (#30); it is in their feed too.
    Outbreak,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Advice => "advice",
            Self::Valve => "valve",
            Self::Weather => "weather",
            Self::Outbreak => "outbreak",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub farmer_id: Uuid,
    pub kind: Kind,
    /// The field it is about.
    pub field_id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub severity: Severity,
}

pub trait Notifier: Send + Sync {
    /// Hands `n` over for delivery and returns without waiting for it. Delivery problems are
    /// logged and counted, not returned: what the farmer is told is in the feed either way.
    fn send(&self, n: Notification) -> BoxFuture<'_, Result<()>>;
}

/// Writes notifications to the log instead of sending them.
pub struct LogNotifier;

impl Notifier for LogNotifier {
    fn send(&self, n: Notification) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            tracing::info!(
                farmer_id = %n.farmer_id,
                kind = n.kind.as_str(),
                title = n.title,
                body = n.body,
                severity = n.severity.as_str(),
                "notification (log only)"
            );
            Ok(())
        })
    }
}
