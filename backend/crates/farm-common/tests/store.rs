//! Store integration tests against a live ScyllaDB with the schema applied.
//!
//! Ignored by a plain `cargo test`. Run them with `make it` (or in CI's integration job), which
//! starts ScyllaDB, applies `schema/` and runs `cargo test --workspace -- --ignored`.
//! They connect with the usual `SCYLLA_*` variables (default `127.0.0.1:9042`, keyspace `farm`)
//! and use fresh random ids, so they never touch the sample data and can share a dev database.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use farm_common::{Config, Store, Uses, db::DecisionRecord};
use scylla::client::{session::Session, session_builder::SessionBuilder};
use scylla::value::Counter;
use uuid::Uuid;

/// Local config with a generous timeout: a cold CI container answers its first queries slowly.
fn config() -> Config {
    Config::from_lookup(Uses::default(), |key| match key {
        "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
        _ => std::env::var(key).ok(),
    })
    .expect("test config")
}

/// The store under test plus a raw session for setting up rows and checking writes.
async fn connect() -> (Store, Session) {
    let cfg = config();
    let store = Store::connect(&cfg).await.expect("Store::connect");
    let mut builder = SessionBuilder::new()
        .known_nodes(&cfg.scylla_nodes)
        .use_keyspace(&cfg.scylla_keyspace, false);
    if let Some(auth) = &cfg.scylla_auth {
        builder = builder.user(&auth.username, auth.password.expose());
    }
    let raw = builder.build().await.expect("raw session");
    (store, raw)
}

/// Inserts a `field_state` row like the seed script does.
async fn insert_field(raw: &Session, field_id: Uuid, farmer_id: Option<Uuid>) {
    let thresholds: HashMap<&str, f32> = [("moisture_low", 25.0), ("moisture_high", 35.0)].into();
    raw.query_unpaged(
        "INSERT INTO field_state (field_id, farmer_id, crop, stage, grid_cell, soil_moisture, \
         automation_enabled, auto_threshold, max_litres_day, thresholds) \
         VALUES (?, ?, 'rice', 'tillering', 'cell-it', 18.0, true, 0.9, 4000, ?)",
        (field_id, farmer_id, thresholds),
    )
    .await
    .expect("insert field_state");
}

/// Truncated to milliseconds, the precision of a CQL `timestamp`.
fn now_ms() -> DateTime<Utc> {
    DateTime::from_timestamp_millis(Utc::now().timestamp_millis()).expect("valid now")
}

fn decision(field_id: Uuid, farmer_id: Option<Uuid>, title: &str) -> DecisionRecord<'static> {
    DecisionRecord {
        field_id,
        farmer_id,
        kind: "irrigate",
        inputs_json: r#"{"moisture_recent":[18.0]}"#.into(),
        output_json: r#"{"irrigate":{"litres":1200}}"#.into(),
        confidence: 0.91,
        model_version: "it-1",
        guard_result: "advise",
        action: "irrigate",
        litres: Some(1200.0),
        title: title.into(),
        reason: "Soil is dry".into(),
        soil_moisture: Some(18.0),
        ends_hold: false,
        review_farm: None,
    }
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn field_state_round_trips() {
    let (store, raw) = connect().await;
    let field_id = Uuid::new_v4();
    let farmer_id = Uuid::new_v4();
    insert_field(&raw, field_id, Some(farmer_id)).await;

    let state = store
        .field_state(field_id)
        .await
        .expect("query")
        .expect("row exists");
    assert_eq!(state.field_id, field_id);
    assert_eq!(state.farmer_id, Some(farmer_id));
    assert_eq!(state.crop, "rice");
    assert_eq!(state.stage, "tillering");
    assert_eq!(state.soil_moisture, Some(18.0));
    assert!(state.automation_enabled);
    assert_eq!(state.auto_threshold, 0.9);
    assert_eq!(state.max_litres_day, 4000.0);
    assert_eq!(state.moisture_target_low(), 25.0);
    assert_eq!(state.last_decision, None);
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn missing_field_state_is_none() {
    let (store, _) = connect().await;
    assert!(
        store
            .field_state(Uuid::new_v4())
            .await
            .expect("query")
            .is_none()
    );
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn device_field_finds_registered_devices_only() {
    let (store, raw) = connect().await;
    let (device_id, field_id) = (Uuid::new_v4(), Uuid::new_v4());
    raw.query_unpaged(
        "INSERT INTO devices (device_id, field_id, kind) VALUES (?, ?, 'soil')",
        (device_id, field_id),
    )
    .await
    .expect("insert device");

    assert_eq!(
        store.device_field(device_id).await.expect("query"),
        Some(field_id)
    );
    assert_eq!(
        store.device_field(Uuid::new_v4()).await.expect("query"),
        None
    );
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn insert_reading_writes_one_row_per_metric_and_marks_device_seen() {
    let (store, raw) = connect().await;
    let device_id = Uuid::new_v4();
    let ts = now_ms();
    let metrics: HashMap<String, f32> =
        [("soil_moisture".into(), 21.5), ("soil_temp".into(), 28.0)].into();

    store
        .insert_reading(device_id, ts, &metrics, Some(3.9))
        .await
        .expect("insert_reading");

    let rows = raw
        .query_unpaged(
            "SELECT metric, value, ts FROM sensor_readings WHERE device_id = ? AND day = ?",
            (device_id, ts.date_naive()),
        )
        .await
        .expect("select readings")
        .into_rows_result()
        .expect("rows");
    let mut got: Vec<(String, f32, DateTime<Utc>)> = rows
        .rows::<(String, f32, DateTime<Utc>)>()
        .expect("typed rows")
        .collect::<Result<_, _>>()
        .expect("decode");
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        got,
        vec![
            ("soil_moisture".into(), 21.5, ts),
            ("soil_temp".into(), 28.0, ts)
        ]
    );

    let (last_seen, battery) = raw
        .query_unpaged(
            "SELECT last_seen, battery FROM device_status WHERE device_id = ?",
            (device_id,),
        )
        .await
        .expect("select device_status")
        .into_rows_result()
        .expect("rows")
        .single_row::<(DateTime<Utc>, f32)>()
        .expect("one status row");
    assert_eq!(last_seen, ts);
    assert_eq!(battery, 3.9);
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn record_decision_writes_log_state_counter_and_feed() {
    let (store, raw) = connect().await;
    let (field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4());
    insert_field(&raw, field_id, Some(farmer_id)).await;
    let now = Utc::now();

    let decision_id = store
        .record_decision(
            &decision(field_id, Some(farmer_id), "Water now: 1200 L"),
            now,
        )
        .await
        .expect("record_decision");
    assert_eq!(
        decision_id.get_version_num(),
        1,
        "decision ids are timeuuids"
    );

    // Audit log, in this month's partition.
    let (kind, confidence, model, guard) = raw
        .query_unpaged(
            "SELECT kind, confidence, model_version, guard_result FROM decision_log \
             WHERE field_id = ? AND month = ?",
            (field_id, farm_common::db::month_key(now)),
        )
        .await
        .expect("select decision_log")
        .into_rows_result()
        .expect("rows")
        .single_row::<(String, f32, String, String)>()
        .expect("one log row");
    assert_eq!(
        (kind.as_str(), confidence, model.as_str(), guard.as_str()),
        ("irrigate", 0.91, "it-1", "advise")
    );

    // The loop's memory now holds the decision.
    let state = store
        .field_state(field_id)
        .await
        .expect("query")
        .expect("row");
    assert_eq!(state.last_decision.as_deref(), Some("irrigate"));

    // Counter.
    let (decisions,) = raw
        .query_unpaged(
            "SELECT decisions FROM field_counters WHERE field_id = ? AND day = ?",
            (field_id, now.date_naive()),
        )
        .await
        .expect("select counters")
        .into_rows_result()
        .expect("rows")
        .single_row::<(Counter,)>()
        .expect("one counter row");
    assert_eq!(decisions.0, 1);

    // Farmer feed: the decision, still new.
    let feed = store.feed(farmer_id, 10).await.expect("feed");
    assert_eq!(feed.len(), 1);
    let item = &feed[0];
    assert_eq!(item.decision_id, decision_id);
    assert_eq!(item.field_id, field_id);
    assert_eq!(item.title, "Water now: 1200 L");
    assert_eq!(item.reason, "Soil is dry");
    assert_eq!(item.status, "new");
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn decision_without_farmer_is_logged_but_not_in_any_feed() {
    let (store, raw) = connect().await;
    let field_id = Uuid::new_v4();
    insert_field(&raw, field_id, None).await;
    let now = Utc::now();

    store
        .record_decision(&decision(field_id, None, "Water now"), now)
        .await
        .expect("record_decision");

    let logged = raw
        .query_unpaged(
            "SELECT decision_id FROM decision_log WHERE field_id = ? AND month = ?",
            (field_id, farm_common::db::month_key(now)),
        )
        .await
        .expect("select")
        .into_rows_result()
        .expect("rows")
        .rows_num();
    assert_eq!(logged, 1);
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn feed_is_newest_first_and_limited() {
    let (store, raw) = connect().await;
    let (field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4());
    insert_field(&raw, field_id, Some(farmer_id)).await;
    let start = Utc::now();

    for i in 0..3 {
        store
            .record_decision(
                &decision(field_id, Some(farmer_id), &format!("advice {i}")),
                start + Duration::seconds(i),
            )
            .await
            .expect("record_decision");
    }

    let titles: Vec<String> = store
        .feed(farmer_id, 2)
        .await
        .expect("feed")
        .into_iter()
        .map(|i| i.title)
        .collect();
    assert_eq!(titles, ["advice 2", "advice 1"]);
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn count_evaluation_increments_without_a_decision() {
    let (store, raw) = connect().await;
    let field_id = Uuid::new_v4();
    let now = Utc::now();

    store.count_evaluation(field_id, now).await.expect("count");
    store.count_evaluation(field_id, now).await.expect("count");

    let (evaluations, decisions) = raw
        .query_unpaged(
            "SELECT evaluations, decisions FROM field_counters WHERE field_id = ? AND day = ?",
            (field_id, now.date_naive()),
        )
        .await
        .expect("select counters")
        .into_rows_result()
        .expect("rows")
        .single_row::<(Counter, Option<Counter>)>()
        .expect("one counter row");
    assert_eq!(evaluations.0, 2);
    assert_eq!(decisions, None);
}

/// A user row as sign-up writes it, so `contact` finds them.
async fn insert_user(raw: &Session) -> Uuid {
    let id = Uuid::new_v4();
    raw.query_unpaged(
        "INSERT INTO users (user_id, phone, role) VALUES (?, '+85512345678', 'farmer')",
        (id,),
    )
    .await
    .expect("insert user");
    id
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn a_push_token_belongs_to_the_last_user_who_registered_it() {
    let (store, raw) = connect().await;
    let (first, second) = (insert_user(&raw).await, insert_user(&raw).await);
    let phone = format!("shared-phone-{}", Uuid::new_v4());
    let tokens = |user| {
        let store = &store;
        async move {
            store
                .contact(user)
                .await
                .expect("contact")
                .expect("user")
                .push_tokens
        }
    };

    // The first farmer's session expires on the phone, so the app cannot remove the token; then
    // someone else signs in on it.
    store
        .save_push_token(first, &phone, "android", Utc::now())
        .await
        .expect("first registers");
    store
        .save_push_token(second, &phone, "android", Utc::now())
        .await
        .expect("second registers");
    assert!(
        tokens(first).await.is_empty(),
        "taken from the first farmer"
    );
    assert_eq!(tokens(second).await, std::slice::from_ref(&phone));
    assert_eq!(
        store.push_token_owner(&phone).await.expect("owner"),
        Some(second)
    );

    // A stale removal by the first farmer leaves the second one's registration alone.
    store
        .remove_push_token(first, &phone)
        .await
        .expect("stale remove");
    assert_eq!(tokens(second).await, std::slice::from_ref(&phone));
    assert_eq!(
        store.push_token_owner(&phone).await.expect("owner"),
        Some(second)
    );

    // Renewing keeps it; signing out clears it.
    store
        .save_push_token(second, &phone, "android", Utc::now())
        .await
        .expect("renew");
    assert_eq!(tokens(second).await, std::slice::from_ref(&phone));
    store
        .remove_push_token(second, &phone)
        .await
        .expect("sign out");
    assert!(tokens(second).await.is_empty());
    assert_eq!(store.push_token_owner(&phone).await.expect("owner"), None);
}

#[tokio::test]
#[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
async fn alerts_are_newest_first_across_days_and_limited() {
    use farm_common::db::SentNotification;

    let (store, _raw) = connect().await;
    let (farmer_id, field_id) = (Uuid::new_v4(), Uuid::new_v4());
    let now = Utc::now();
    let note = |title: &'static str, kind: &'static str| SentNotification {
        farmer_id,
        kind,
        field_id: Some(field_id),
        severity: if kind == "valve" { "severe" } else { "normal" },
        title,
        body: "body",
        channels: "push,sms",
    };
    // Written now (the timeuuid is the write time); filed under today and two days ago.
    store
        .record_notification(&note("two days ago", "advice"), now - Duration::days(2))
        .await
        .expect("record");
    store
        .record_notification(&note("today, first", "advice"), now)
        .await
        .expect("record");
    store
        .record_notification(&note("today, valve", "valve"), now)
        .await
        .expect("record");

    let alerts = store.alerts(farmer_id, 20, now).await.expect("alerts");
    let titles: Vec<&str> = alerts.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, ["today, valve", "today, first", "two days ago"]);
    assert_eq!(alerts[0].kind, "valve");
    assert_eq!(alerts[0].field_id, Some(field_id));
    assert_eq!(alerts[0].channels, ["push", "sms"]);

    let two = store.alerts(farmer_id, 2, now).await.expect("alerts");
    assert_eq!(two.len(), 2, "limited");
    assert!(
        store
            .alerts(farmer_id, 20, now + Duration::days(10))
            .await
            .expect("alerts")
            .is_empty(),
        "older than a week"
    );
}
