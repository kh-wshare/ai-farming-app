//! ScyllaDB access.
//!
//! Rules (tech spec §4.3 and §5):
//! * every statement is prepared once at startup and names a full partition key;
//! * reads that drive decisions and all writes use `LOCAL_QUORUM`, dashboard reads `LOCAL_ONE`;
//! * counter updates are **not** idempotent, so they are never retried automatically.

use std::{borrow::Cow, collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use scylla::{
    client::{session::Session, session_builder::SessionBuilder},
    response::query_result::QueryResult,
    serialize::row::SerializeRow,
    statement::{Consistency, SerialConsistency, prepared::PreparedStatement},
    value::{Counter, CqlTimeuuid, CqlValue, Row},
};
use uuid::Uuid;

use crate::{
    Config,
    model::{FieldState, ForecastHour, Hold},
    outbreak::Outbreak,
};

/// Shared handle to the session plus every prepared statement the services use.
#[derive(Clone)]
pub struct Store {
    session: Arc<Session>,
    q: Arc<Statements>,
}

struct Statements {
    get_field_state: PreparedStatement,
    update_field_decision: PreparedStatement,
    add_weather_alerts: PreparedStatement,
    add_outbreak_alerts: PreparedStatement,
    list_outbreaks: PreparedStatement,
    insert_reading: PreparedStatement,
    update_device_seen: PreparedStatement,
    get_device_field: PreparedStatement,
    insert_decision: PreparedStatement,
    incr_evaluations: PreparedStatement,
    incr_decisions: PreparedStatement,
    insert_feed: PreparedStatement,
    insert_review: PreparedStatement,
    get_feed: PreparedStatement,
    get_forecast: PreparedStatement,
    insert_forecast: PreparedStatement,
    list_cells: PreparedStatement,
    fields_in_cell: PreparedStatement,
    get_field_devices: PreparedStatement,
    get_field_profile: PreparedStatement,
    get_readings_since: PreparedStatement,
    get_water_today: PreparedStatement,
    update_field_observed: PreparedStatement,
    insert_command: PreparedStatement,
    update_command: PreparedStatement,
    get_commands: PreparedStatement,
    incr_water: PreparedStatement,
    incr_alerts: PreparedStatement,
    get_feed_item: PreparedStatement,
    get_feed_decision: PreparedStatement,
    get_logged_decision: PreparedStatement,
    get_field_decisions: PreparedStatement,
    get_decision: PreparedStatement,
    set_decision_feedback: PreparedStatement,
    set_feed_status: PreparedStatement,
    set_hold: PreparedStatement,
    clear_hold: PreparedStatement,
    get_contact: PreparedStatement,
    get_push_tokens: PreparedStatement,
    insert_push_token: PreparedStatement,
    delete_push_token: PreparedStatement,
    get_push_token_owner: PreparedStatement,
    insert_push_token_owner: PreparedStatement,
    delete_push_token_owner: PreparedStatement,
    update_last_sync: PreparedStatement,
    count_notifications: PreparedStatement,
    insert_notification: PreparedStatement,
    get_notifications: PreparedStatement,
}

/// How to reach a user (FR-12).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contact {
    /// In E.164.
    pub phone: Option<String>,
    /// When their app last fetched the feed.
    pub last_sync_at: Option<DateTime<Utc>>,
    /// FCM registration tokens, one per phone they are signed in on.
    pub push_tokens: Vec<String>,
}

/// Longest feed title and reason, in characters. With these a full feed page (50 items) stays
/// under 50 KB (NFR-09) even in a script of 3 bytes a character, such as Khmer. The decision log
/// keeps the whole reason in `output`.
pub const FEED_TITLE_MAX: usize = 60;
pub const FEED_REASON_MAX: usize = 160;

/// Watering advice under this confidence goes to the farm's agronomist for review (FR-15).
pub const REVIEW_BELOW: f32 = 0.7;

/// `s` cut to at most `max` characters, the last one "…" when it is cut.
pub fn clip(s: &str, max: usize) -> Cow<'_, str> {
    match s.char_indices().nth(max) {
        None => Cow::Borrowed(s),
        Some(_) => {
            let keep: String = s.chars().take(max.saturating_sub(1)).collect();
            Cow::Owned(keep + "…")
        }
    }
}

/// A notification as farm-notify delivered it (`record_notification`).
#[derive(Debug, Clone, PartialEq)]
pub struct SentNotification<'a> {
    pub farmer_id: Uuid,
    /// `advice` or `valve`.
    pub kind: &'a str,
    pub field_id: Option<Uuid>,
    /// `normal` or `severe`.
    pub severity: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    /// `push`, `sms` or `push,sms`.
    pub channels: &'a str,
}

/// A delivered notification in the farmer's Alerts list (FR-12).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Alert {
    /// Timeuuid, unique per notification.
    pub alert_id: Uuid,
    pub sent_at: DateTime<Utc>,
    /// `advice` or `valve`; empty on notifications sent before V011.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_id: Option<Uuid>,
    pub severity: String,
    pub title: String,
    pub body: String,
    /// How it reached the farmer: `push` and/or `sms`.
    pub channels: Vec<String>,
}

/// How many days of notifications the Alerts list reaches back (they are kept 30).
pub const ALERT_DAYS: i64 = 7;

/// One item in a farmer's recommendations feed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct FeedItem {
    pub created_at: Uuid,
    pub field_id: Uuid,
    pub decision_id: Uuid,
    pub title: String,
    pub reason: String,
    pub confidence: f32,
    pub status: String,
    /// `irrigate`, `auto` or `wait`; absent on items written before V008.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub litres: Option<f32>,
}

/// A `decision_log` row as the API shows it (tech spec §3.5).
/// A field's details as the decision loop uses them (`fields_by_farm`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FieldProfile {
    pub area_ha: Option<f32>,
    pub soil_type: Option<String>,
    pub planting_date: Option<NaiveDate>,
}

#[derive(Debug, Clone)]
pub struct LoggedDecision {
    pub decision_id: Uuid,
    pub kind: String,
    /// JSON: what the loop looked at (moisture, rain, water used today).
    pub inputs: Option<String>,
    /// JSON: the model's [`crate::model::Proposal`].
    pub output: Option<String>,
    pub confidence: f32,
    pub model_version: String,
    pub guard_result: String,
    /// The farmer's answer: `accept`, `reject` or `snooze`.
    pub feedback: Option<String>,
}

type LoggedRow = (
    CqlTimeuuid,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<f32>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl From<LoggedRow> for LoggedDecision {
    fn from(r: LoggedRow) -> Self {
        Self {
            decision_id: Uuid::from(r.0),
            kind: r.1.unwrap_or_default(),
            inputs: r.2,
            output: r.3,
            confidence: r.4.unwrap_or_default(),
            model_version: r.5.unwrap_or_default(),
            guard_result: r.6.unwrap_or_default(),
            feedback: r.7,
        }
    }
}

/// A decision in its farmer's feed, with its log row.
#[derive(Debug, Clone)]
pub struct FeedDecision {
    pub field_id: Uuid,
    pub title: String,
    pub reason: String,
    pub status: String,
    pub log: LoggedDecision,
}

/// A valve command as stored in `valve_commands` (FR-11).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandRow {
    pub cmd_id: Uuid,
    pub device_id: Uuid,
    pub litres: f32,
    pub status: String,
    pub attempts: i32,
    pub sent_at: DateTime<Utc>,
    pub acked_at: Option<DateTime<Utc>>,
    pub litres_delivered: Option<f32>,
}

/// How a valve command ended.
#[derive(Debug, Clone, Copy)]
pub struct CommandEnd<'a> {
    /// `done`, `failed`, `expired` or `no_ack`.
    pub status: &'a str,
    pub attempts: i32,
    pub acked_at: Option<DateTime<Utc>>,
    pub litres_delivered: Option<f32>,
}

/// A decision as the farmer who got it can answer it: its feed item and its `decision_log` row.
#[derive(Debug, Clone)]
pub struct AnswerableDecision {
    pub farmer_id: Uuid,
    pub decision_id: Uuid,
    pub field_id: Uuid,
    pub month: String,
    pub kind: String,
    /// Seconds each row has left, so updating one does not outlive the rest of it.
    feed_ttl: i32,
    log_ttl: i32,
}

/// The farmer's answer to a decision (FR-10).
#[derive(Debug, Clone, Copy)]
pub struct Feedback<'a> {
    /// `accept`, `reject` or `snooze` (`decision_log.feedback`).
    pub action: &'a str,
    /// `accepted`, `rejected` or `snoozed` (`feed_by_farmer.status`).
    pub status: &'a str,
    pub note: Option<&'a str>,
    pub by: Uuid,
    pub at: DateTime<Utc>,
}

/// What an answer does to the field's [`Hold`].
#[derive(Debug, Clone, PartialEq)]
pub enum HoldChange {
    Keep,
    Set(Hold),
    Clear,
}

/// Everything recorded about one decision (tech spec §3.5).
#[derive(Debug, Clone)]
pub struct DecisionRecord<'a> {
    pub field_id: Uuid,
    pub farmer_id: Option<Uuid>,
    pub kind: &'a str,
    pub inputs_json: String,
    pub output_json: String,
    pub confidence: f32,
    pub model_version: &'a str,
    pub guard_result: &'a str,
    /// The feed item's `action`: `irrigate`, `auto` or `wait`.
    pub action: &'a str,
    pub litres: Option<f32>,
    pub title: String,
    pub reason: String,
    pub soil_moisture: Option<f32>,
    /// The decision gives held-back advice whose hold is over, so the hold is removed.
    pub ends_hold: bool,
    /// Queue the decision for review by the agronomists of this farm ([`REVIEW_BELOW`]).
    pub review_farm: Option<Uuid>,
}

/// `decision_log.kind` of a severe weather alert.
pub const WEATHER_ALERT: &str = "weather_alert";
/// `decision_log.kind` of a warning about a pest reported nearby (#30).
pub const OUTBREAK_ALERT: &str = "outbreak_alert";

/// What an alert is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertType {
    /// Severe weather (UC-4): remembered in `field_state.weather_alerts`.
    Weather,
    /// A pest reported nearby (#30): remembered in `field_state.outbreak_alerts`.
    Outbreak,
}

impl AlertType {
    /// `decision_log.kind`.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Weather => WEATHER_ALERT,
            Self::Outbreak => OUTBREAK_ALERT,
        }
    }

    /// The feed item's `action`.
    pub fn action(self) -> &'static str {
        match self {
            Self::Weather => "weather",
            Self::Outbreak => "outbreak",
        }
    }
}

/// An alert for one field ([`Store::record_alert`]).
pub struct AlertRecord<'a> {
    pub of: AlertType,
    pub field_id: Uuid,
    pub farmer_id: Option<Uuid>,
    pub inputs_json: String,
    pub output_json: String,
    /// How sure the forecast or report is; shown with the alert.
    pub confidence: f32,
    pub model_version: &'a str,
    pub title: String,
    pub reason: String,
    /// Added to the field's map for [`AlertRecord::of`]: weather kind → when the event ends, or
    /// pest → when the farmer was warned.
    pub told: HashMap<String, DateTime<Utc>>,
}

/// A decision waiting for an agronomist (`review_by_farm`, FR-15).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ReviewItem {
    pub farm_id: Uuid,
    pub decision_id: Uuid,
    pub field_id: Uuid,
    pub farmer_id: Option<Uuid>,
    /// `low_confidence` (the engine) or `farmer_reported` (rejected with a note).
    pub why: String,
    /// The farmer's note, for `farmer_reported`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub title: String,
    pub reason: String,
    pub confidence: f32,
}

/// `field_state` as Q3 reads it; more columns than the tuple impls take.
#[derive(scylla::DeserializeRow)]
struct FieldStateRow {
    field_id: Uuid,
    farm_id: Option<Uuid>,
    farmer_id: Option<Uuid>,
    crop: Option<String>,
    stage: Option<String>,
    grid_cell: Option<String>,
    soil_moisture: Option<f32>,
    last_reading_at: Option<DateTime<Utc>>,
    last_decision: Option<String>,
    last_decision_id: Option<CqlTimeuuid>,
    automation_enabled: Option<bool>,
    auto_threshold: Option<f32>,
    max_litres_day: Option<f32>,
    thresholds: Option<HashMap<String, f32>>,
    hold_kind: Option<String>,
    hold_until: Option<DateTime<Utc>>,
    hold_repeat: Option<bool>,
    weather_alerts: Option<HashMap<String, DateTime<Utc>>>,
    outbreak_alerts: Option<HashMap<String, DateTime<Utc>>>,
}

impl Store {
    pub async fn connect(cfg: &Config) -> Result<Self> {
        let mut builder = SessionBuilder::new()
            .known_nodes(&cfg.scylla_nodes)
            .use_keyspace(&cfg.scylla_keyspace, false);
        if let Some(auth) = &cfg.scylla_auth {
            builder = builder.user(&auth.username, auth.password.expose());
        }
        let session = builder
            .build()
            .await
            .with_context(|| format!("cannot connect to ScyllaDB at {:?}", cfg.scylla_nodes))?;
        // Before preparing: a missing table is then one clear error, not a failed prepare.
        crate::schema::check(&session, &cfg.scylla_keyspace, crate::schema::MIGRATIONS).await?;

        let t = cfg.db_timeout;
        let q = Statements {
            get_field_state: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT field_id, farm_id, farmer_id, crop, stage, grid_cell, soil_moisture, last_reading_at, \
                 last_decision, last_decision_id, automation_enabled, auto_threshold, max_litres_day, \
                 thresholds, hold_kind, hold_until, hold_repeat, weather_alerts, outbreak_alerts \
                 FROM field_state \
                 WHERE field_id = ?").await?,
            add_weather_alerts: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE field_state SET weather_alerts = weather_alerts + ? WHERE field_id = ?").await?,
            add_outbreak_alerts: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE field_state SET outbreak_alerts = outbreak_alerts + ? WHERE field_id = ?").await?,
            list_outbreaks: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT reported_at, field_id, pest, crop, grid_cell, confidence \
                 FROM outbreaks_by_region WHERE region_id = ? AND week = ? LIMIT 200").await?,
            update_field_decision: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE field_state SET last_decision = ?, last_decision_id = ?, last_decided_at = ?, \
                 soil_moisture = ? WHERE field_id = ?").await?,
            insert_reading: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO sensor_readings (device_id, day, ts, metric, value) VALUES (?, ?, ?, ?, ?)").await?,
            update_device_seen: prepare(&session, t, Consistency::LocalOne, true,
                "UPDATE device_status SET last_seen = ?, battery = ? WHERE device_id = ?").await?,
            get_device_field: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT field_id FROM devices WHERE device_id = ?").await?,
            insert_decision: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO decision_log (field_id, month, decision_id, kind, inputs, output, confidence, \
                 model_version, guard_result) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)").await?,
            incr_evaluations: prepare(&session, t, Consistency::LocalQuorum, false,
                "UPDATE field_counters SET evaluations = evaluations + 1 WHERE field_id = ? AND day = ?").await?,
            incr_decisions: prepare(&session, t, Consistency::LocalQuorum, false,
                "UPDATE field_counters SET decisions = decisions + 1 WHERE field_id = ? AND day = ?").await?,
            insert_feed: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO feed_by_farmer (farmer_id, created_at, field_id, decision_id, title, reason, \
                 confidence, status, action, litres) VALUES (?, ?, ?, ?, ?, ?, ?, 'new', ?, ?)").await?,
            insert_review: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO review_by_farm (farm_id, decision_id, field_id, farmer_id, why, note, title, \
                 reason, confidence) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)").await?,
            get_feed: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT created_at, field_id, decision_id, title, reason, confidence, status, action, litres \
                 FROM feed_by_farmer WHERE farmer_id = ? LIMIT ?").await?,
            get_forecast: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT forecast_at, hour, rain_mm, temp_c, humidity, wind_kmh, weather_code FROM weather_by_cell \
                 WHERE grid_cell = ? LIMIT 48").await?,
            insert_forecast: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO weather_by_cell (grid_cell, forecast_at, hour, rain_mm, temp_c, humidity, \
                 wind_kmh, weather_code) VALUES (?, ?, ?, ?, ?, ?, ?, ?)").await?,
            list_cells: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT grid_cell FROM weather_cells WHERE shard = ?").await?,
            fields_in_cell: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT field_id FROM fields_by_cell WHERE grid_cell = ?").await?,
            get_field_devices: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT device_id, kind FROM devices_by_field WHERE field_id = ?").await?,
            get_field_profile: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT area_ha, soil_type, planting_date FROM fields_by_farm WHERE farm_id = ? AND field_id = ?").await?,
            get_readings_since: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT ts, metric, value FROM sensor_readings WHERE device_id = ? AND day = ? AND ts > ?").await?,
            get_water_today: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT water_litres FROM field_counters WHERE field_id = ? AND day = ?").await?,
            update_field_observed: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE field_state SET soil_moisture = ?, last_reading_at = ? WHERE field_id = ?").await?,
            insert_command: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO valve_commands (field_id, month, cmd_id, device_id, litres, status, attempts, \
                 sent_at, expires_at) VALUES (?, ?, ?, ?, ?, 'sent', 1, ?, ?)").await?,
            update_command: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE valve_commands SET status = ?, attempts = ?, acked_at = ?, litres_delivered = ? \
                 WHERE field_id = ? AND month = ? AND cmd_id = ?").await?,
            get_commands: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT cmd_id, device_id, litres, status, attempts, sent_at, acked_at, litres_delivered \
                 FROM valve_commands WHERE field_id = ? AND month = ? LIMIT ?").await?,
            incr_water: prepare(&session, t, Consistency::LocalQuorum, false,
                "UPDATE field_counters SET water_litres = water_litres + ?, actions_taken = actions_taken + 1 \
                 WHERE field_id = ? AND day = ?").await?,
            incr_alerts: prepare(&session, t, Consistency::LocalQuorum, false,
                "UPDATE field_counters SET alerts_sent = alerts_sent + 1 WHERE field_id = ? AND day = ?").await?,
            get_feed_item: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT field_id, decision_id, TTL(title) FROM feed_by_farmer \
                 WHERE farmer_id = ? AND created_at = ?").await?,
            get_feed_decision: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT field_id, decision_id, title, reason, status FROM feed_by_farmer \
                 WHERE farmer_id = ? AND created_at = ?").await?,
            get_logged_decision: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT decision_id, kind, inputs, output, confidence, model_version, guard_result, feedback \
                 FROM decision_log WHERE field_id = ? AND month = ? AND decision_id = ?").await?,
            get_field_decisions: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT decision_id, kind, inputs, output, confidence, model_version, guard_result, feedback \
                 FROM decision_log WHERE field_id = ? AND month = ? LIMIT ?").await?,
            get_decision: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT kind, TTL(kind) FROM decision_log WHERE field_id = ? AND month = ? AND decision_id = ?").await?,
            set_decision_feedback: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE decision_log USING TTL ? SET feedback = ?, feedback_note = ?, feedback_by = ?, \
                 feedback_at = ? WHERE field_id = ? AND month = ? AND decision_id = ?").await?,
            set_feed_status: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE feed_by_farmer USING TTL ? SET status = ? WHERE farmer_id = ? AND created_at = ?").await?,
            set_hold: prepare(&session, t, Consistency::LocalQuorum, true,
                "UPDATE field_state SET hold_kind = ?, hold_until = ?, hold_repeat = ? WHERE field_id = ?").await?,
            clear_hold: prepare(&session, t, Consistency::LocalQuorum, true,
                "DELETE hold_kind, hold_until, hold_repeat FROM field_state WHERE field_id = ?").await?,
            get_contact: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT phone, last_sync_at FROM users WHERE user_id = ?").await?,
            get_push_tokens: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT device_token FROM push_tokens WHERE user_id = ? LIMIT 20").await?,
            insert_push_token: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO push_tokens (user_id, device_token, platform, updated_at) VALUES (?, ?, ?, ?)").await?,
            delete_push_token: prepare(&session, t, Consistency::LocalQuorum, true,
                "DELETE FROM push_tokens WHERE user_id = ? AND device_token = ?").await?,
            get_push_token_owner: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT user_id FROM push_token_owner WHERE device_token = ?").await?,
            insert_push_token_owner: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO push_token_owner (device_token, user_id, updated_at) VALUES (?, ?, ?)").await?,
            delete_push_token_owner: prepare(&session, t, Consistency::LocalQuorum, true,
                "DELETE FROM push_token_owner WHERE device_token = ?").await?,
            update_last_sync: prepare(&session, t, Consistency::LocalOne, true,
                "UPDATE users SET last_sync_at = ? WHERE user_id = ?").await?,
            count_notifications: prepare(&session, t, Consistency::LocalQuorum, true,
                "SELECT COUNT(*) FROM notifications_by_farmer WHERE farmer_id = ? AND day = ? \
                 AND sent_at > maxTimeuuid(?)").await?,
            insert_notification: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO notifications_by_farmer (farmer_id, day, sent_at, channels, severity, title, \
                 kind, field_id, body) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)").await?,
            get_notifications: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT sent_at, channels, severity, title, kind, field_id, body \
                 FROM notifications_by_farmer WHERE farmer_id = ? AND day = ? LIMIT ?").await?,
        };

        tracing::info!(nodes = ?cfg.scylla_nodes, keyspace = %cfg.scylla_keyspace, "connected to ScyllaDB");
        Ok(Self {
            session: Arc::new(session),
            q: Arc::new(q),
        })
    }

    /// Runs a prepared statement and records its latency in `db_query_seconds{op="read"|"write"}`,
    /// which the load test gates on (tech spec §12: p99 read < 5 ms, write < 3 ms).
    async fn exec(&self, ps: &PreparedStatement, values: impl SerializeRow) -> Result<QueryResult> {
        let op = if ps.get_statement().trim_start().starts_with("SELECT") {
            "read"
        } else {
            "write"
        };
        let started = std::time::Instant::now();
        let result = self.session.execute_unpaged(ps, values).await;
        metrics::histogram!("db_query_seconds", "op" => op).record(started.elapsed().as_secs_f64());
        Ok(result?)
    }

    /// The session, for a service that prepares statements of its own (farm-api's sign-in).
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    /// Q3: the loop's working memory.
    pub async fn field_state(&self, field_id: Uuid) -> Result<Option<FieldState>> {
        let rows = self
            .exec(&self.q.get_field_state, (field_id,))
            .await?
            .into_rows_result()?;
        let Some(r) = rows.maybe_first_row::<FieldStateRow>()? else {
            return Ok(None);
        };
        let hold = match (r.hold_kind, r.hold_until) {
            (Some(kind), Some(until)) => Some(Hold {
                kind,
                until,
                repeat: r.hold_repeat.unwrap_or(false),
            }),
            _ => None,
        };
        Ok(Some(FieldState {
            field_id: r.field_id,
            farm_id: r.farm_id,
            farmer_id: r.farmer_id,
            crop: r.crop.unwrap_or_default(),
            stage: r.stage.unwrap_or_default(),
            grid_cell: r.grid_cell.unwrap_or_default(),
            soil_moisture: r.soil_moisture,
            last_reading_at: r.last_reading_at,
            last_decision: r.last_decision,
            last_decision_id: r.last_decision_id.map(Uuid::from),
            hold,
            automation_enabled: r.automation_enabled.unwrap_or(false),
            auto_threshold: r.auto_threshold.unwrap_or(0.85),
            max_litres_day: r.max_litres_day.unwrap_or(0.0),
            thresholds: r.thresholds.unwrap_or_default(),
            weather_alerts: r.weather_alerts.unwrap_or_default(),
            outbreak_alerts: r.outbreak_alerts.unwrap_or_default(),
        }))
    }

    /// Which field a device belongs to (cached by callers).
    pub async fn device_field(&self, device_id: Uuid) -> Result<Option<Uuid>> {
        let rows = self
            .exec(&self.q.get_device_field, (device_id,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .maybe_first_row::<(Option<Uuid>,)>()?
            .and_then(|(f,)| f))
    }

    /// Q1 + Q2: store one reading (one row per metric) and mark the device as seen.
    pub async fn insert_reading(
        &self,
        device_id: Uuid,
        ts: DateTime<Utc>,
        metrics: &HashMap<String, f32>,
        battery: Option<f32>,
    ) -> Result<()> {
        let day = ts.date_naive();
        for (metric, value) in metrics {
            self.exec(
                &self.q.insert_reading,
                (device_id, day, ts, metric.as_str(), *value),
            )
            .await?;
        }
        self.exec(&self.q.update_device_seen, (ts, battery, device_id))
            .await?;
        Ok(())
    }

    /// Counts an evaluation that produced no change (tech spec §3.5).
    pub async fn count_evaluation(&self, field_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.exec(&self.q.incr_evaluations, (field_id, now.date_naive()))
            .await?;
        Ok(())
    }

    /// Q6–Q9: write a decision to the log, the field state, the counters and the farmer's feed.
    /// Non-counter writes are idempotent on `decision_id`, so the caller may retry the whole call.
    pub async fn record_decision(
        &self,
        d: &DecisionRecord<'_>,
        now: DateTime<Utc>,
    ) -> Result<Uuid> {
        let decision_id = new_timeuuid();
        let tid = CqlTimeuuid::from(decision_id);
        // From the id, so an answer to the decision finds its partition (Q12).
        let month = timeuuid_month(decision_id).unwrap_or_else(|| month_key(now));
        let day: NaiveDate = now.date_naive();

        let log = self.exec(
            &self.q.insert_decision,
            (
                d.field_id,
                month.as_str(),
                tid,
                d.kind,
                d.inputs_json.as_str(),
                d.output_json.as_str(),
                d.confidence,
                d.model_version,
                d.guard_result,
            ),
        );
        let state = self.exec(
            &self.q.update_field_decision,
            (d.kind, tid, now, d.soil_moisture, d.field_id),
        );
        let counter = self.exec(&self.q.incr_decisions, (d.field_id, day));
        // Before the feed item: an answer to this decision may set a new hold.
        let hold = async {
            if d.ends_hold {
                self.exec(&self.q.clear_hold, (d.field_id,)).await?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let (a, b, c, h) = tokio::join!(log, state, counter, hold);
        a?;
        b?;
        c?;
        h?;

        if let Some(farmer_id) = d.farmer_id {
            self.exec(
                &self.q.insert_feed,
                (
                    farmer_id,
                    tid,
                    d.field_id,
                    tid,
                    clip(&d.title, FEED_TITLE_MAX).as_ref(),
                    clip(&d.reason, FEED_REASON_MAX).as_ref(),
                    d.confidence,
                    d.action,
                    d.litres,
                ),
            )
            .await?;
        }
        if let Some(farm_id) = d.review_farm {
            self.queue_review(&ReviewItem {
                farm_id,
                decision_id,
                field_id: d.field_id,
                farmer_id: d.farmer_id,
                why: "low_confidence".into(),
                note: None,
                title: d.title.clone(),
                reason: d.reason.clone(),
                confidence: d.confidence,
            })
            .await?;
        }
        Ok(decision_id)
    }

    /// Records an alert: severe weather (UC-4) or a pest reported nearby (#30). It goes in the
    /// decision log ([`AlertType::kind`]) and the farmer's feed ([`AlertType::action`]), is
    /// counted in `alerts_sent`, and is remembered in `field_state` so it is told once. Unlike
    /// [`Store::record_decision`] it leaves `last_decision` alone: the field's advice has not
    /// changed.
    pub async fn record_alert(&self, a: &AlertRecord<'_>, now: DateTime<Utc>) -> Result<Uuid> {
        let decision_id = new_timeuuid();
        let tid = CqlTimeuuid::from(decision_id);
        let month = timeuuid_month(decision_id).unwrap_or_else(|| month_key(now));
        let log = self.exec(
            &self.q.insert_decision,
            (
                a.field_id,
                month.as_str(),
                tid,
                a.of.kind(),
                a.inputs_json.as_str(),
                a.output_json.as_str(),
                a.confidence,
                a.model_version,
                crate::model::guard::NOT_AN_ACTION,
            ),
        );
        let remember = match a.of {
            AlertType::Weather => &self.q.add_weather_alerts,
            AlertType::Outbreak => &self.q.add_outbreak_alerts,
        };
        let told = self.exec(remember, (&a.told, a.field_id));
        let counter = self.exec(&self.q.incr_alerts, (a.field_id, now.date_naive()));
        let (l, t, c) = tokio::join!(log, told, counter);
        l?;
        t?;
        c?;
        if let Some(farmer_id) = a.farmer_id {
            self.exec(
                &self.q.insert_feed,
                (
                    farmer_id,
                    tid,
                    a.field_id,
                    tid,
                    clip(&a.title, FEED_TITLE_MAX).as_ref(),
                    clip(&a.reason, FEED_REASON_MAX).as_ref(),
                    a.confidence,
                    a.of.action(),
                    None::<f32>,
                ),
            )
            .await?;
        }
        Ok(decision_id)
    }

    /// A region's outbreaks in one ISO week, newest first (Q10).
    pub async fn outbreaks(&self, region_id: &str, week: &str) -> Result<Vec<Outbreak>> {
        type Row = (
            CqlTimeuuid,
            Option<Uuid>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<f32>,
        );
        let rows = self
            .exec(&self.q.list_outbreaks, (region_id, week))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<Row>()? {
            let (id, field_id, pest, crop, grid_cell, confidence) = r?;
            let Some(reported_at) = timeuuid_time(id.into()) else {
                continue;
            };
            out.push(Outbreak {
                reported_at,
                field_id,
                pest: pest.unwrap_or_default(),
                crop: crop.unwrap_or_default(),
                grid_cell: grid_cell.unwrap_or_default(),
                confidence: confidence.unwrap_or(1.0),
            });
        }
        Ok(out)
    }

    /// Puts a decision in its farm's review queue. Idempotent on the decision.
    pub async fn queue_review(&self, r: &ReviewItem) -> Result<()> {
        self.exec(
            &self.q.insert_review,
            (
                r.farm_id,
                CqlTimeuuid::from(r.decision_id),
                r.field_id,
                r.farmer_id,
                r.why.as_str(),
                r.note.as_deref(),
                r.title.as_str(),
                r.reason.as_str(),
                r.confidence,
            ),
        )
        .await?;
        Ok(())
    }

    /// Records a valve command as sent (attempt 1). `cmd_id` is a timeuuid (the decision_id).
    pub async fn insert_command(
        &self,
        field_id: Uuid,
        cmd_id: Uuid,
        device_id: Uuid,
        litres: f32,
        sent_at: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<()> {
        self.exec(
            &self.q.insert_command,
            (
                field_id,
                command_month(cmd_id, sent_at),
                CqlTimeuuid::from(cmd_id),
                device_id,
                litres,
                sent_at,
                expires_at,
            ),
        )
        .await?;
        Ok(())
    }

    /// Records how a command ended: the valve's answer, or `no_ack`.
    pub async fn finish_command(
        &self,
        field_id: Uuid,
        cmd_id: Uuid,
        sent_at: DateTime<Utc>,
        end: &CommandEnd<'_>,
    ) -> Result<()> {
        self.exec(
            &self.q.update_command,
            (
                end.status,
                end.attempts,
                end.acked_at,
                end.litres_delivered,
                field_id,
                command_month(cmd_id, sent_at),
                CqlTimeuuid::from(cmd_id),
            ),
        )
        .await?;
        Ok(())
    }

    /// A field's commands sent in `month` (`YYYY-MM`), newest first.
    pub async fn commands(
        &self,
        field_id: Uuid,
        month: &str,
        limit: i32,
    ) -> Result<Vec<CommandRow>> {
        type Row = (
            CqlTimeuuid,
            Uuid,
            Option<f32>,
            Option<String>,
            Option<i32>,
            Option<DateTime<Utc>>,
            Option<DateTime<Utc>>,
            Option<f32>,
        );
        let rows = self
            .exec(&self.q.get_commands, (field_id, month, limit))
            .await?
            .into_rows_result()?;
        rows.rows::<Row>()?
            .map(|r| {
                let r = r?;
                Ok(CommandRow {
                    cmd_id: r.0.into(),
                    device_id: r.1,
                    litres: r.2.unwrap_or(0.0),
                    status: r.3.unwrap_or_default(),
                    attempts: r.4.unwrap_or(0),
                    sent_at: r.5.unwrap_or_default(),
                    acked_at: r.6,
                    litres_delivered: r.7,
                })
            })
            .collect()
    }

    /// Water a valve delivered, counted towards the daily cap, plus one action taken.
    /// A counter: never retried automatically.
    pub async fn count_watering(
        &self,
        field_id: Uuid,
        litres: f32,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let litres = Counter(litres.max(0.0).round() as i64);
        self.exec(&self.q.incr_water, (litres, field_id, now.date_naive()))
            .await?;
        Ok(())
    }

    /// One alert sent to the farmer (a counter: never retried automatically).
    pub async fn count_alert(&self, field_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.exec(&self.q.incr_alerts, (field_id, now.date_naive()))
            .await?;
        Ok(())
    }

    /// Q5: the newest forecast for a cell, as `(forecast_at, hours oldest first)`.
    pub async fn forecast(
        &self,
        grid_cell: &str,
    ) -> Result<Option<(DateTime<Utc>, Vec<ForecastHour>)>> {
        type Row = (
            DateTime<Utc>,
            DateTime<Utc>,
            Option<f32>,
            Option<f32>,
            Option<f32>,
            Option<f32>,
            Option<i16>,
        );
        let rows = self
            .exec(&self.q.get_forecast, (grid_cell,))
            .await?
            .into_rows_result()?;
        let mut newest = None;
        let mut hours = Vec::new();
        for r in rows.rows::<Row>()? {
            let (forecast_at, hour, rain_mm, temp_c, humidity, wind_kmh, weather_code) = r?;
            // Rows run newest forecast first; stop where an older forecast begins.
            if *newest.get_or_insert(forecast_at) != forecast_at {
                break;
            }
            hours.push(ForecastHour {
                hour,
                rain_mm: rain_mm.unwrap_or_default(),
                temp_c: temp_c.unwrap_or_default(),
                humidity: humidity.unwrap_or_default(),
                wind_kmh: wind_kmh.unwrap_or_default(),
                weather_code,
            });
        }
        Ok(newest.map(|at| (at, hours)))
    }

    /// Stores one forecast for a cell (one row per hour). Idempotent on `(cell, forecast_at)`.
    pub async fn write_forecast(
        &self,
        grid_cell: &str,
        forecast_at: DateTime<Utc>,
        hours: &[ForecastHour],
    ) -> Result<()> {
        let writes = hours.iter().map(|h| {
            self.exec(
                &self.q.insert_forecast,
                (
                    grid_cell,
                    forecast_at,
                    h.hour,
                    h.rain_mm,
                    h.temp_c,
                    h.humidity,
                    h.wind_kmh,
                    h.weather_code,
                ),
            )
        });
        futures::future::try_join_all(writes).await?;
        Ok(())
    }

    /// The grid cells listed in one `weather_cells` shard.
    pub async fn weather_cells(&self, shard: i32) -> Result<Vec<String>> {
        let rows = self
            .exec(&self.q.list_cells, (shard,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .rows::<(String,)>()?
            .map(|r| r.map(|(c,)| c))
            .collect::<Result<_, _>>()?)
    }

    /// Q13: every field in a grid cell (weather fan-out).
    pub async fn fields_in_cell(&self, grid_cell: &str) -> Result<Vec<Uuid>> {
        let rows = self
            .exec(&self.q.fields_in_cell, (grid_cell,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .rows::<(Uuid,)>()?
            .map(|r| r.map(|(f,)| f))
            .collect::<Result<_, _>>()?)
    }

    /// Devices paired with a field, as `(device_id, kind)`.
    pub async fn field_devices(&self, field_id: Uuid) -> Result<Vec<(Uuid, String)>> {
        let rows = self
            .exec(&self.q.get_field_devices, (field_id,))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<(Uuid, Option<String>)>()? {
            let (device_id, kind) = r?;
            out.push((device_id, kind.unwrap_or_default()));
        }
        Ok(out)
    }

    /// What the decision loop needs from a field's details row: area, soil and planting date.
    pub async fn field_profile(&self, farm_id: Uuid, field_id: Uuid) -> Result<FieldProfile> {
        let rows = self
            .exec(&self.q.get_field_profile, (farm_id, field_id))
            .await?
            .into_rows_result()?;
        let row = rows
            .maybe_first_row::<(Option<f32>, Option<String>, Option<NaiveDate>)>()?
            .unwrap_or_default();
        Ok(FieldProfile {
            area_ha: row.0,
            soil_type: row.1,
            planting_date: row.2,
        })
    }

    /// Q4: a device's readings on `day` newer than `since`, newest first, as `(ts, metric, value)`.
    pub async fn readings_since(
        &self,
        device_id: Uuid,
        day: NaiveDate,
        since: DateTime<Utc>,
    ) -> Result<Vec<(DateTime<Utc>, String, f32)>> {
        let rows = self
            .exec(&self.q.get_readings_since, (device_id, day, since))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<(DateTime<Utc>, String, Option<f32>)>()? {
            let (ts, metric, value) = r?;
            if let Some(v) = value {
                out.push((ts, metric, v));
            }
        }
        Ok(out)
    }

    /// Litres of water already given to a field on `day` (the safety guard's daily cap).
    pub async fn water_used(&self, field_id: Uuid, day: NaiveDate) -> Result<f32> {
        let rows = self
            .exec(&self.q.get_water_today, (field_id, day))
            .await?
            .into_rows_result()?;
        Ok(rows
            .maybe_first_row::<(Option<Counter>,)>()?
            .and_then(|(c,)| c)
            .map_or(0.0, |c| c.0 as f32))
    }

    /// Q6 for an evaluation: the newest reading the loop has seen.
    pub async fn update_field_observed(
        &self,
        field_id: Uuid,
        soil_moisture: f32,
        last_reading_at: DateTime<Utc>,
    ) -> Result<()> {
        self.exec(
            &self.q.update_field_observed,
            (soil_moisture, last_reading_at, field_id),
        )
        .await?;
        Ok(())
    }

    /// The farmer's decision `decision_id`: in their feed and in the decision log. `None` for
    /// anyone else's, or one that has expired.
    pub async fn answerable_decision(
        &self,
        farmer_id: Uuid,
        decision_id: Uuid,
    ) -> Result<Option<AnswerableDecision>> {
        let Some(month) = timeuuid_month(decision_id) else {
            return Ok(None);
        };
        let tid = CqlTimeuuid::from(decision_id);
        let rows = self
            .exec(&self.q.get_feed_item, (farmer_id, tid))
            .await?
            .into_rows_result()?;
        type FeedRow = (Option<Uuid>, Option<CqlTimeuuid>, Option<i32>);
        let Some((Some(field_id), Some(id), feed_ttl)) = rows.maybe_first_row::<FeedRow>()? else {
            return Ok(None);
        };
        if Uuid::from(id) != decision_id {
            return Ok(None);
        }
        let rows = self
            .exec(&self.q.get_decision, (field_id, month.as_str(), tid))
            .await?
            .into_rows_result()?;
        let Some((kind, log_ttl)) = rows.maybe_first_row::<(Option<String>, Option<i32>)>()? else {
            return Ok(None);
        };
        Ok(Some(AnswerableDecision {
            farmer_id,
            decision_id,
            field_id,
            month,
            kind: kind.unwrap_or_default(),
            // No TTL (0) keeps the update without one too.
            feed_ttl: feed_ttl.unwrap_or(0),
            log_ttl: log_ttl.unwrap_or(0),
        }))
    }

    /// Q12: stores the farmer's answer in the decision log and the feed, and changes the field's
    /// hold. Idempotent: the same answer again writes the same values.
    pub async fn record_feedback(
        &self,
        d: &AnswerableDecision,
        f: &Feedback<'_>,
        hold: &HoldChange,
    ) -> Result<()> {
        let tid = CqlTimeuuid::from(d.decision_id);
        let log = self.exec(
            &self.q.set_decision_feedback,
            (
                d.log_ttl,
                f.action,
                f.note,
                f.by,
                f.at,
                d.field_id,
                d.month.as_str(),
                tid,
            ),
        );
        let feed = self.exec(
            &self.q.set_feed_status,
            (d.feed_ttl, f.status, d.farmer_id, tid),
        );
        let hold = async {
            match hold {
                HoldChange::Keep => {}
                HoldChange::Set(h) => {
                    self.exec(
                        &self.q.set_hold,
                        (h.kind.as_str(), h.until, h.repeat, d.field_id),
                    )
                    .await?;
                }
                HoldChange::Clear => {
                    self.exec(&self.q.clear_hold, (d.field_id,)).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::try_join!(log, feed, hold)?;
        Ok(())
    }

    /// How to reach `user_id`: phone, last sync and push tokens. `None` when there is no user row.
    pub async fn contact(&self, user_id: Uuid) -> Result<Option<Contact>> {
        let user = self.exec(&self.q.get_contact, (user_id,));
        let tokens = self.exec(&self.q.get_push_tokens, (user_id,));
        let (user, tokens) = tokio::try_join!(user, tokens)?;
        let user = user.into_rows_result()?;
        let Some((phone, last_sync_at)) =
            user.maybe_first_row::<(Option<String>, Option<DateTime<Utc>>)>()?
        else {
            return Ok(None);
        };
        let push_tokens = tokens
            .into_rows_result()?
            .rows::<(String,)>()?
            .map(|r| r.map(|(t,)| t))
            .collect::<Result<_, _>>()?;
        Ok(Some(Contact {
            phone,
            last_sync_at,
            push_tokens,
        }))
    }

    /// Registers (or renews, resetting its 60-day TTL) a phone's push token. A token belongs to
    /// the last user who registered it: registering one that another user holds takes it from
    /// them. A phone signed out with an expired session cannot remove its token, and the next
    /// person to sign in on it must not get the first one's notifications.
    pub async fn save_push_token(
        &self,
        user_id: Uuid,
        token: &str,
        platform: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        if let Some(previous) = self.push_token_owner(token).await?
            && previous != user_id
        {
            self.exec(&self.q.delete_push_token, (previous, token))
                .await?;
        }
        let owner = self.exec(&self.q.insert_push_token_owner, (token, user_id, now));
        let row = self.exec(&self.q.insert_push_token, (user_id, token, platform, now));
        tokio::try_join!(owner, row)?;
        Ok(())
    }

    /// Forgets a push token: on sign-out, or when FCM says it is no longer registered. The
    /// token's owner is cleared only if it is still `user_id`.
    pub async fn remove_push_token(&self, user_id: Uuid, token: &str) -> Result<()> {
        self.exec(&self.q.delete_push_token, (user_id, token))
            .await?;
        if self.push_token_owner(token).await? == Some(user_id) {
            self.exec(&self.q.delete_push_token_owner, (token,)).await?;
        }
        Ok(())
    }

    /// The user a push token belongs to now (V009). `None` for tokens registered before V009
    /// until their app registers them again.
    pub async fn push_token_owner(&self, token: &str) -> Result<Option<Uuid>> {
        let rows = self
            .exec(&self.q.get_push_token_owner, (token,))
            .await?
            .into_rows_result()?;
        Ok(rows.maybe_first_row::<(Uuid,)>()?.map(|(u,)| u))
    }

    /// The user's app has just fetched the feed.
    pub async fn mark_synced(&self, user_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.exec(&self.q.update_last_sync, (now, user_id)).await?;
        Ok(())
    }

    /// Notifications delivered to the farmer after `since` (at most a day ago).
    pub async fn notifications_since(&self, farmer_id: Uuid, since: DateTime<Utc>) -> Result<u32> {
        let today = Utc::now().date_naive();
        let mut days = vec![today];
        if since.date_naive() < today {
            days.push(since.date_naive());
        }
        let counts = days.into_iter().map(|day| async move {
            let rows = self
                .exec(&self.q.count_notifications, (farmer_id, day, since))
                .await?
                .into_rows_result()?;
            Ok::<_, anyhow::Error>(rows.first_row::<(i64,)>()?.0)
        });
        let total: i64 = futures::future::try_join_all(counts)
            .await?
            .into_iter()
            .sum();
        Ok(u32::try_from(total).unwrap_or(u32::MAX))
    }

    /// Records a delivered notification: what the rate limit counts and the Alerts list shows.
    pub async fn record_notification(
        &self,
        n: &SentNotification<'_>,
        at: DateTime<Utc>,
    ) -> Result<()> {
        self.exec(
            &self.q.insert_notification,
            (
                n.farmer_id,
                at.date_naive(),
                CqlTimeuuid::from(new_timeuuid()),
                n.channels,
                n.severity,
                n.title,
                n.kind,
                n.field_id,
                n.body,
            ),
        )
        .await?;
        Ok(())
    }

    /// The farmer's notifications of the last [`ALERT_DAYS`] days, newest first, at most
    /// `limit`. Reads one day's partition at a time and stops once it has enough.
    pub async fn alerts(
        &self,
        farmer_id: Uuid,
        limit: i32,
        now: DateTime<Utc>,
    ) -> Result<Vec<Alert>> {
        type Row = (
            CqlTimeuuid,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<Uuid>,
            Option<String>,
        );
        let mut out = Vec::new();
        for days_ago in 0..ALERT_DAYS {
            let left = limit - out.len() as i32;
            if left <= 0 {
                break;
            }
            let day = (now - chrono::Duration::days(days_ago)).date_naive();
            let rows = self
                .exec(&self.q.get_notifications, (farmer_id, day, left))
                .await?
                .into_rows_result()?;
            for r in rows.rows::<Row>()? {
                let (id, channels, severity, title, kind, field_id, body) = r?;
                let alert_id = Uuid::from(id);
                out.push(Alert {
                    alert_id,
                    sent_at: timeuuid_time(alert_id).unwrap_or(now),
                    kind: kind.unwrap_or_default(),
                    field_id,
                    severity: severity.unwrap_or_else(|| "normal".into()),
                    title: title.unwrap_or_default(),
                    body: body.unwrap_or_default(),
                    channels: channels
                        .unwrap_or_default()
                        .split(',')
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned)
                        .collect(),
                });
            }
        }
        Ok(out)
    }

    /// The farmer's decision `decision_id`, from their feed and the decision log. `None` for
    /// anyone else's, or one that has expired.
    pub async fn feed_decision(
        &self,
        farmer_id: Uuid,
        decision_id: Uuid,
    ) -> Result<Option<FeedDecision>> {
        let Some(month) = timeuuid_month(decision_id) else {
            return Ok(None);
        };
        let tid = CqlTimeuuid::from(decision_id);
        type FeedRow = (
            Option<Uuid>,
            Option<CqlTimeuuid>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows = self
            .exec(&self.q.get_feed_decision, (farmer_id, tid))
            .await?
            .into_rows_result()?;
        let Some((Some(field_id), Some(id), title, reason, status)) =
            rows.maybe_first_row::<FeedRow>()?
        else {
            return Ok(None);
        };
        if Uuid::from(id) != decision_id {
            return Ok(None);
        }
        let rows = self
            .exec(&self.q.get_logged_decision, (field_id, month.as_str(), tid))
            .await?
            .into_rows_result()?;
        let Some(log) = rows
            .maybe_first_row::<LoggedRow>()?
            .map(LoggedDecision::from)
        else {
            return Ok(None);
        };
        Ok(Some(FeedDecision {
            field_id,
            title: title.unwrap_or_default(),
            reason: reason.unwrap_or_default(),
            status: status.unwrap_or_else(|| "new".into()),
            log,
        }))
    }

    /// A field's newest decisions in the given months (`'2026-12'`), newest first, at most
    /// `limit` in all. Pass the months newest first.
    pub async fn field_decisions(
        &self,
        field_id: Uuid,
        months: &[String],
        limit: usize,
    ) -> Result<Vec<LoggedDecision>> {
        let mut out = Vec::new();
        for month in months {
            if out.len() >= limit {
                break;
            }
            let left = i32::try_from(limit - out.len()).unwrap_or(i32::MAX);
            let rows = self
                .exec(
                    &self.q.get_field_decisions,
                    (field_id, month.as_str(), left),
                )
                .await?
                .into_rows_result()?;
            for r in rows.rows::<LoggedRow>()? {
                out.push(LoggedDecision::from(r?));
            }
        }
        Ok(out)
    }

    /// Q11: newest recommendations for a farmer.
    pub async fn feed(&self, farmer_id: Uuid, limit: i32) -> Result<Vec<FeedItem>> {
        type Row = (
            CqlTimeuuid,
            Option<Uuid>,
            Option<CqlTimeuuid>,
            Option<String>,
            Option<String>,
            Option<f32>,
            Option<String>,
            Option<String>,
            Option<f32>,
        );
        let rows = self
            .exec(&self.q.get_feed, (farmer_id, limit))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<Row>()? {
            let r = r?;
            out.push(FeedItem {
                created_at: Uuid::from(r.0),
                field_id: r.1.unwrap_or_default(),
                decision_id: r.2.map(Uuid::from).unwrap_or_default(),
                title: r.3.unwrap_or_default(),
                reason: r.4.unwrap_or_default(),
                confidence: r.5.unwrap_or_default(),
                status: r.6.unwrap_or_else(|| "new".into()),
                action: r.7.filter(|a| !a.is_empty()),
                litres: r.8,
            });
        }
        Ok(out)
    }
}

/// Prepares `cql` with the given consistency, the configured timeout and the retry policy's
/// idempotency flag. Every service prepares its statements this way, once at startup.
pub async fn prepare(
    session: &Session,
    timeout: Duration,
    consistency: Consistency,
    idempotent: bool,
    cql: &str,
) -> Result<PreparedStatement> {
    let mut ps = session
        .prepare(cql)
        .await
        .with_context(|| format!("prepare failed: {cql}"))?;
    ps.set_consistency(consistency);
    ps.set_request_timeout(Some(timeout));
    ps.set_is_idempotent(idempotent);
    Ok(ps)
}

/// Marks a conditional statement (`… IF …`): serial phase in the local datacenter. Prepare it
/// as not idempotent, so a timed-out LWT, which may have been applied, is never retried.
pub fn lwt(mut ps: PreparedStatement) -> PreparedStatement {
    ps.set_serial_consistency(Some(SerialConsistency::LocalSerial));
    ps
}

/// Whether a lightweight transaction (`… IF …`) was applied. ScyllaDB returns `[applied]` plus a
/// varying set of the row's columns, so the row is read untyped.
pub fn lwt_applied(result: QueryResult) -> Result<bool> {
    let rows = result.into_rows_result()?;
    let row: Row = rows.first_row().context("empty LWT result")?;
    let at = rows
        .column_specs()
        .iter()
        .position(|c| c.name() == "[applied]")
        .context("LWT result has no [applied] column")?;
    Ok(matches!(
        row.columns.get(at),
        Some(Some(CqlValue::Boolean(true)))
    ))
}

/// `'2026-12'` style bucket used by `decision_log`.
pub fn month_key(t: DateTime<Utc>) -> String {
    format!("{:04}-{:02}", t.year(), t.month())
}

/// A timeuuid's time; `None` for an id that is not a timeuuid.
pub fn timeuuid_time(id: Uuid) -> Option<DateTime<Utc>> {
    let (secs, nanos) = id.get_timestamp()?.to_unix();
    DateTime::from_timestamp(i64::try_from(secs).ok()?, nanos)
}

/// The month bucket of a timeuuid's time; `None` for an id that is not a timeuuid.
pub fn timeuuid_month(id: Uuid) -> Option<String> {
    timeuuid_time(id).map(month_key)
}

/// The `valve_commands` month of a command: from its timeuuid, else when it was sent.
fn command_month(cmd_id: Uuid, sent_at: DateTime<Utc>) -> String {
    timeuuid_month(cmd_id).unwrap_or_else(|| month_key(sent_at))
}

/// Version-1 (time-based) UUID for `timeuuid` columns.
pub fn new_timeuuid() -> Uuid {
    let node: [u8; 6] = rand_node();
    Uuid::now_v1(&node)
}

fn rand_node() -> [u8; 6] {
    let b = Uuid::new_v4().into_bytes();
    // Set the multicast bit, as RFC 4122 asks for random node ids.
    [b[0] | 0x01, b[1], b[2], b[3], b[4], b[5]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn month_key_is_zero_padded() {
        let t = Utc
            .with_ymd_and_hms(2026, 3, 9, 12, 0, 0)
            .single()
            .expect("valid date");
        assert_eq!(month_key(t), "2026-03");
    }

    #[test]
    fn timeuuids_are_version_1() {
        assert_eq!(new_timeuuid().get_version_num(), 1);
    }

    #[test]
    fn clip_cuts_by_characters() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("exactly10!", 10), "exactly10!");
        assert_eq!(clip("eleven char", 10), "eleven ch…");
        assert_eq!(clip(&"ក".repeat(12), 10).chars().count(), 10);
    }

    #[test]
    fn a_timeuuid_knows_its_month() {
        let before = Utc::now();
        let id = new_timeuuid();
        let month = timeuuid_month(id).expect("timeuuid");
        assert!(month == month_key(before) || month == month_key(Utc::now()));
        assert_eq!(timeuuid_month(Uuid::new_v4()), None, "not a timeuuid");
    }
}
