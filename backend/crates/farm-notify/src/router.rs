//! Picks the channels for a notification and delivers it (FR-12).

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use chrono::{DateTime, Utc};
use farm_common::{
    NotifyConfig, Store,
    db::{Contact, SentNotification, clip},
};
use tokio::sync::Semaphore;

use crate::{
    BoxFuture, Notification, Notifier, Severity, push::PushOutcome, push::PushSender, push_sender,
    sms::SmsOutcome, sms::SmsSender, sms_sender,
};

/// Longest SMS, in characters: two segments of plain text, five in Khmer.
const SMS_MAX: usize = 300;
/// Deliveries in flight at once per engine worker; more wait their turn.
const IN_FLIGHT: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Normal notifications per farmer per hour.
    pub max_per_hour: u32,
    /// The app has not synced for longer than this: send an SMS too.
    pub sms_after: Duration,
}

/// Which channels a notification goes out on, or why it does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Send { push: bool, sms: bool },
    Drop(&'static str),
}

/// The channels for a notification to a farmer reachable at `contact`, who has had
/// `sent_last_hour` notifications in the last hour:
///
/// * push to every phone with a token;
/// * SMS too when the alert is severe, the app has not synced for `sms_after`, or there is no
///   push token;
/// * a normal notification over the hourly limit is dropped (it is still in the feed). Severe
///   ones are always sent.
pub fn plan(
    contact: Option<&Contact>,
    severity: Severity,
    sent_last_hour: u32,
    now: DateTime<Utc>,
    limits: Limits,
) -> Plan {
    let Some(c) = contact else {
        return Plan::Drop("no_contact");
    };
    if severity == Severity::Normal && sent_last_hour >= limits.max_per_hour {
        return Plan::Drop("rate_limit");
    }
    let push = !c.push_tokens.is_empty();
    let stale = c
        .last_sync_at
        .is_none_or(|t| (now - t).to_std().unwrap_or_default() > limits.sms_after);
    let sms = c.phone.is_some() && (severity == Severity::Severe || stale || !push);
    if push || sms {
        Plan::Send { push, sms }
    } else {
        Plan::Drop("no_channel")
    }
}

/// What happened to one notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// Sent on these channels (`push`, `sms`).
    Sent(Vec<&'static str>),
    Dropped(&'static str),
    /// Every channel tried failed.
    Failed,
}

/// The engine's [`Notifier`]: looks the farmer up, applies [`plan`], sends, and records what was
/// sent in `notifications_by_farmer` (which the rate limit counts). Cheap to clone.
#[derive(Clone)]
pub struct Router(Arc<Inner>);

struct Inner {
    store: Store,
    push: Arc<dyn PushSender>,
    sms: Arc<dyn SmsSender>,
    limits: Limits,
    in_flight: Arc<Semaphore>,
}

impl Router {
    pub fn new(
        store: Store,
        push: Arc<dyn PushSender>,
        sms: Arc<dyn SmsSender>,
        limits: Limits,
    ) -> Self {
        Self(Arc::new(Inner {
            store,
            push,
            sms,
            limits,
            in_flight: Arc::new(Semaphore::new(IN_FLIGHT)),
        }))
    }

    pub fn from_config(store: Store, cfg: &NotifyConfig) -> Result<Self> {
        Ok(Self::new(
            store,
            push_sender(&cfg.push)?,
            sms_sender(&cfg.sms)?,
            Limits {
                max_per_hour: cfg.max_per_hour,
                sms_after: cfg.sms_after,
            },
        ))
    }

    /// Delivers `n` now and says what happened. [`Notifier::send`] runs this in the background.
    pub async fn deliver(&self, n: &Notification) -> Result<Delivery> {
        let me = &self.0;
        let now = Utc::now();
        let contact = me.store.contact(n.farmer_id).await?;
        let sent_last_hour = match (&contact, n.severity) {
            (Some(_), Severity::Normal) => {
                me.store
                    .notifications_since(n.farmer_id, now - chrono::Duration::hours(1))
                    .await?
            }
            _ => 0,
        };
        let (push, sms) = match plan(contact.as_ref(), n.severity, sent_last_hour, now, me.limits) {
            Plan::Send { push, sms } => (push, sms),
            Plan::Drop(why) => {
                metrics::counter!("notifications_dropped_total", "reason" => why).increment(1);
                tracing::info!(farmer_id = %n.farmer_id, reason = why, title = n.title, "notification not sent");
                return Ok(Delivery::Dropped(why));
            }
        };
        let contact = contact.unwrap_or_default();
        let mut channels = Vec::new();

        if push {
            let mut pushed = false;
            for token in &contact.push_tokens {
                match me.push.send(token, &n.title, &n.body).await {
                    Ok(PushOutcome::Sent) => pushed = true,
                    Ok(PushOutcome::Unregistered) => {
                        me.store.remove_push_token(n.farmer_id, token).await?;
                    }
                    Err(e) => {
                        metrics::counter!("notification_errors_total", "channel" => "push")
                            .increment(1);
                        tracing::warn!(farmer_id = %n.farmer_id, error = %format!("{e:#}"), "push failed");
                    }
                }
            }
            if pushed {
                channels.push("push");
            }
        }
        // SMS when planned, or when every push failed.
        if let Some(phone) = &contact.phone
            && (sms || channels.is_empty())
        {
            let text = clip(&format!("{}: {}", n.title, n.body), SMS_MAX).into_owned();
            match me.sms.send(phone, &text).await {
                Ok(SmsOutcome::Sent) => channels.push("sms"),
                Ok(SmsOutcome::Refused(why)) => {
                    metrics::counter!("notification_errors_total", "channel" => "sms").increment(1);
                    tracing::warn!(farmer_id = %n.farmer_id, why, "SMS refused by the gateway");
                }
                Err(e) => {
                    metrics::counter!("notification_errors_total", "channel" => "sms").increment(1);
                    tracing::warn!(farmer_id = %n.farmer_id, error = %format!("{e:#}"), "SMS failed");
                }
            }
        }

        if channels.is_empty() {
            return Ok(Delivery::Failed);
        }
        for channel in &channels {
            metrics::counter!("notifications_total", "channel" => *channel).increment(1);
        }
        me.store
            .record_notification(
                &SentNotification {
                    farmer_id: n.farmer_id,
                    kind: n.kind.as_str(),
                    field_id: n.field_id,
                    severity: n.severity.as_str(),
                    title: &n.title,
                    body: &n.body,
                    channels: &channels.join(","),
                },
                now,
            )
            .await?;
        Ok(Delivery::Sent(channels))
    }
}

impl Notifier for Router {
    fn send(&self, n: Notification) -> BoxFuture<'_, Result<()>> {
        let router = self.clone();
        Box::pin(async move {
            // Off the loop's path: a slow gateway must not hold up decisions.
            tokio::spawn(async move {
                let Ok(_permit) = router.0.in_flight.clone().acquire_owned().await else {
                    return;
                };
                if let Err(e) = router.deliver(&n).await {
                    metrics::counter!("notification_errors_total", "channel" => "lookup")
                        .increment(1);
                    tracing::warn!(farmer_id = %n.farmer_id, error = %format!("{e:#}"), "notification failed");
                }
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        max_per_hour: 6,
        sms_after: Duration::from_secs(6 * 3600),
    };

    fn contact(phone: bool, tokens: usize, synced_hours_ago: Option<i64>) -> Contact {
        Contact {
            phone: phone.then(|| "+85512345678".to_owned()),
            last_sync_at: synced_hours_ago.map(|h| Utc::now() - chrono::Duration::hours(h)),
            push_tokens: (0..tokens).map(|i| format!("tok-{i}")).collect(),
        }
    }

    fn plan_for(c: Option<&Contact>, severity: Severity, sent: u32) -> Plan {
        plan(c, severity, sent, Utc::now(), LIMITS)
    }

    #[test]
    fn push_when_the_app_is_in_use_sms_when_it_is_not() {
        use Severity::*;
        let send = |push, sms| Plan::Send { push, sms };
        // Synced an hour ago, with a token: push only.
        assert_eq!(
            plan_for(Some(&contact(true, 1, Some(1))), Normal, 0),
            send(true, false)
        );
        // Not synced for 7 hours, or never: SMS too.
        assert_eq!(
            plan_for(Some(&contact(true, 1, Some(7))), Normal, 0),
            send(true, true)
        );
        assert_eq!(
            plan_for(Some(&contact(true, 1, None)), Normal, 0),
            send(true, true)
        );
        // No push token: SMS.
        assert_eq!(
            plan_for(Some(&contact(true, 0, Some(1))), Normal, 0),
            send(false, true)
        );
        // Severe: SMS too, even with the app in use.
        assert_eq!(
            plan_for(Some(&contact(true, 2, Some(1))), Severe, 0),
            send(true, true)
        );
        // No phone: push only, however stale.
        assert_eq!(
            plan_for(Some(&contact(false, 1, None)), Severe, 0),
            send(true, false)
        );
    }

    #[test]
    fn normal_notifications_are_rate_limited_severe_ones_are_not() {
        let c = contact(true, 1, Some(1));
        assert_eq!(
            plan_for(Some(&c), Severity::Normal, 5),
            Plan::Send {
                push: true,
                sms: false
            }
        );
        assert_eq!(
            plan_for(Some(&c), Severity::Normal, 6),
            Plan::Drop("rate_limit")
        );
        assert_eq!(
            plan_for(Some(&c), Severity::Severe, 60),
            Plan::Send {
                push: true,
                sms: true
            }
        );
    }

    #[test]
    fn unreachable_farmers_are_dropped() {
        assert_eq!(
            plan_for(None, Severity::Severe, 0),
            Plan::Drop("no_contact")
        );
        assert_eq!(
            plan_for(Some(&contact(false, 0, Some(1))), Severity::Severe, 0),
            Plan::Drop("no_channel")
        );
    }
}
