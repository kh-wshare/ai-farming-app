//! Router against a live ScyllaDB with the schema applied, with recording push and SMS senders.
//! Ignored by a plain `cargo test`; run with `make it`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;
use chrono::Utc;
use farm_common::{Config, Store, Uses};
use farm_notify::{
    BoxFuture, Delivery, Kind, Limits, Notification, PushOutcome, PushSender, Router, Severity,
    SmsOutcome, SmsSender,
};
use uuid::Uuid;

#[derive(Default)]
struct Sent(Mutex<Vec<String>>);

impl Sent {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("lock"))
    }
}

/// Push that records `push:<token>`; the token "gone" is unregistered.
struct Push(Arc<Sent>);

impl PushSender for Push {
    fn send<'a>(
        &'a self,
        token: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<PushOutcome>> {
        Box::pin(async move {
            if token == "gone" {
                return Ok(PushOutcome::Unregistered);
            }
            self.0.0.lock().expect("lock").push(format!("push:{token}"));
            Ok(PushOutcome::Sent)
        })
    }
}

/// SMS that records `sms:<to>:<body>`.
struct Sms(Arc<Sent>);

impl SmsSender for Sms {
    fn send<'a>(&'a self, to: &'a str, body: &'a str) -> BoxFuture<'a, Result<SmsOutcome>> {
        Box::pin(async move {
            self.0
                .0
                .lock()
                .expect("lock")
                .push(format!("sms:{to}:{body}"));
            Ok(SmsOutcome::Sent)
        })
    }
}

async fn setup(max_per_hour: u32) -> (Store, Router, Arc<Sent>) {
    let cfg = Config::from_lookup(Uses::default(), |key| match key {
        "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
        _ => std::env::var(key).ok(),
    })
    .expect("config");
    let store = Store::connect(&cfg).await.expect("connect");
    let sent = Arc::new(Sent::default());
    let router = Router::new(
        store.clone(),
        Arc::new(Push(sent.clone())),
        Arc::new(Sms(sent.clone())),
        Limits {
            max_per_hour,
            sms_after: Duration::from_secs(6 * 3600),
        },
    );
    (store, router, sent)
}

async fn farmer(store: &Store, synced_hours_ago: i64, tokens: &[&str]) -> Uuid {
    let id = Uuid::new_v4();
    store
        .session()
        .query_unpaged(
            "INSERT INTO users (user_id, phone, name, role) VALUES (?, '+85512345678', 'IT', 'farmer')",
            (id,),
        )
        .await
        .expect("insert user");
    store
        .mark_synced(id, Utc::now() - chrono::Duration::hours(synced_hours_ago))
        .await
        .expect("sync");
    for t in tokens {
        store
            .save_push_token(id, t, "android", Utc::now())
            .await
            .expect("token");
    }
    id
}

fn note(farmer_id: Uuid, severity: Severity) -> Notification {
    Notification {
        farmer_id,
        kind: Kind::Advice,
        field_id: None,
        title: "Water now: 1100 L".into(),
        body: "Soil is dry".into(),
        severity,
    }
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn delivers_by_push_and_falls_back_to_sms() {
    let (store, router, sent) = setup(6).await;

    // App in use: push to every live token; an unregistered one is forgotten.
    let active = farmer(&store, 1, &["tok-a", "gone"]).await;
    let d = router
        .deliver(&note(active, Severity::Normal))
        .await
        .expect("deliver");
    assert_eq!(d, Delivery::Sent(vec!["push"]));
    assert_eq!(sent.take(), ["push:tok-a"]);
    let contact = store.contact(active).await.expect("read").expect("contact");
    assert_eq!(contact.push_tokens, ["tok-a"]);
    assert_eq!(
        store
            .notifications_since(active, Utc::now() - chrono::Duration::hours(1))
            .await
            .expect("count"),
        1
    );
    let alerts = store.alerts(active, 20, Utc::now()).await.expect("alerts");
    assert_eq!(alerts.len(), 1);
    let a = &alerts[0];
    assert_eq!(
        (
            a.kind.as_str(),
            a.severity.as_str(),
            a.title.as_str(),
            a.body.as_str()
        ),
        ("advice", "normal", "Water now: 1100 L", "Soil is dry")
    );
    assert_eq!(a.channels, ["push"]);
    assert!((Utc::now() - a.sent_at).num_seconds() < 10);

    // Not synced for 7 hours: SMS too.
    let away = farmer(&store, 7, &["tok-b"]).await;
    let d = router
        .deliver(&note(away, Severity::Normal))
        .await
        .expect("deliver");
    assert_eq!(d, Delivery::Sent(vec!["push", "sms"]));
    assert_eq!(
        sent.take(),
        [
            "push:tok-b",
            "sms:+85512345678:Water now: 1100 L: Soil is dry"
        ]
    );

    // Every push token gone: SMS instead.
    let reinstalled = farmer(&store, 1, &["gone"]).await;
    let d = router
        .deliver(&note(reinstalled, Severity::Normal))
        .await
        .expect("deliver");
    assert_eq!(d, Delivery::Sent(vec!["sms"]));
    sent.take();

    // Someone with no user row is not reachable.
    let d = router
        .deliver(&note(Uuid::new_v4(), Severity::Severe))
        .await
        .expect("deliver");
    assert_eq!(d, Delivery::Dropped("no_contact"));
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn rate_limits_normal_notifications_but_not_severe_ones() {
    let (store, router, sent) = setup(2).await;
    let id = farmer(&store, 1, &["tok"]).await;
    for _ in 0..2 {
        let d = router
            .deliver(&note(id, Severity::Normal))
            .await
            .expect("deliver");
        assert_eq!(d, Delivery::Sent(vec!["push"]));
    }
    let d = router
        .deliver(&note(id, Severity::Normal))
        .await
        .expect("deliver");
    assert_eq!(d, Delivery::Dropped("rate_limit"));
    let d = router
        .deliver(&note(id, Severity::Severe))
        .await
        .expect("deliver");
    assert_eq!(
        d,
        Delivery::Sent(vec!["push", "sms"]),
        "severe: always, and by SMS"
    );
    assert_eq!(sent.take().len(), 4);
}
