//! ScyllaDB access.
//!
//! Rules (tech spec §4.3 and §5):
//! * every statement is prepared once at startup and names a full partition key;
//! * reads that drive decisions and all writes use `LOCAL_QUORUM`, dashboard reads `LOCAL_ONE`;
//! * counter updates are **not** idempotent, so they are never retried automatically.

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use scylla::{
    client::{session::Session, session_builder::SessionBuilder},
    response::query_result::QueryResult,
    statement::{Consistency, SerialConsistency, prepared::PreparedStatement},
    value::{Counter, CqlTimeuuid, CqlValue, Row},
};
use uuid::Uuid;

use crate::{
    Config,
    model::{FieldState, ForecastHour},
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
    insert_reading: PreparedStatement,
    update_device_seen: PreparedStatement,
    get_device_field: PreparedStatement,
    insert_decision: PreparedStatement,
    incr_evaluations: PreparedStatement,
    incr_decisions: PreparedStatement,
    insert_feed: PreparedStatement,
    get_feed: PreparedStatement,
    get_forecast: PreparedStatement,
    insert_forecast: PreparedStatement,
    list_cells: PreparedStatement,
    fields_in_cell: PreparedStatement,
    get_field_devices: PreparedStatement,
    get_field_area: PreparedStatement,
    get_readings_since: PreparedStatement,
    get_water_today: PreparedStatement,
    update_field_observed: PreparedStatement,
    insert_command: PreparedStatement,
    update_command: PreparedStatement,
    get_commands: PreparedStatement,
    incr_water: PreparedStatement,
    incr_alerts: PreparedStatement,
}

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
    pub title: String,
    pub reason: String,
    pub soil_moisture: Option<f32>,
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
                 last_decision, automation_enabled, auto_threshold, max_litres_day, thresholds \
                 FROM field_state WHERE field_id = ?").await?,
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
                 confidence, status) VALUES (?, ?, ?, ?, ?, ?, ?, 'new')").await?,
            get_feed: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT created_at, field_id, decision_id, title, reason, confidence, status \
                 FROM feed_by_farmer WHERE farmer_id = ? LIMIT ?").await?,
            get_forecast: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT forecast_at, hour, rain_mm, temp_c, humidity, wind_kmh FROM weather_by_cell \
                 WHERE grid_cell = ? LIMIT 48").await?,
            insert_forecast: prepare(&session, t, Consistency::LocalQuorum, true,
                "INSERT INTO weather_by_cell (grid_cell, forecast_at, hour, rain_mm, temp_c, humidity, \
                 wind_kmh) VALUES (?, ?, ?, ?, ?, ?, ?)").await?,
            list_cells: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT grid_cell FROM weather_cells WHERE shard = ?").await?,
            fields_in_cell: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT field_id FROM fields_by_cell WHERE grid_cell = ?").await?,
            get_field_devices: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT device_id, kind FROM devices_by_field WHERE field_id = ?").await?,
            get_field_area: prepare(&session, t, Consistency::LocalOne, true,
                "SELECT area_ha FROM fields_by_farm WHERE farm_id = ? AND field_id = ?").await?,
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
        };

        tracing::info!(nodes = ?cfg.scylla_nodes, keyspace = %cfg.scylla_keyspace, "connected to ScyllaDB");
        Ok(Self {
            session: Arc::new(session),
            q: Arc::new(q),
        })
    }

    /// The session, for a service that prepares statements of its own (farm-api's sign-in).
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    /// Q3: the loop's working memory.
    pub async fn field_state(&self, field_id: Uuid) -> Result<Option<FieldState>> {
        type Row = (
            Uuid,
            Option<Uuid>,
            Option<Uuid>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<f32>,
            Option<DateTime<Utc>>,
            Option<String>,
            Option<bool>,
            Option<f32>,
            Option<f32>,
            Option<HashMap<String, f32>>,
        );
        let rows = self
            .session
            .execute_unpaged(&self.q.get_field_state, (field_id,))
            .await?
            .into_rows_result()?;
        let Some(r) = rows.maybe_first_row::<Row>()? else {
            return Ok(None);
        };
        Ok(Some(FieldState {
            field_id: r.0,
            farm_id: r.1,
            farmer_id: r.2,
            crop: r.3.unwrap_or_default(),
            stage: r.4.unwrap_or_default(),
            grid_cell: r.5.unwrap_or_default(),
            soil_moisture: r.6,
            last_reading_at: r.7,
            last_decision: r.8,
            automation_enabled: r.9.unwrap_or(false),
            auto_threshold: r.10.unwrap_or(0.85),
            max_litres_day: r.11.unwrap_or(0.0),
            thresholds: r.12.unwrap_or_default(),
        }))
    }

    /// Which field a device belongs to (cached by callers).
    pub async fn device_field(&self, device_id: Uuid) -> Result<Option<Uuid>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_device_field, (device_id,))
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
            self.session
                .execute_unpaged(
                    &self.q.insert_reading,
                    (device_id, day, ts, metric.as_str(), *value),
                )
                .await?;
        }
        self.session
            .execute_unpaged(&self.q.update_device_seen, (ts, battery, device_id))
            .await?;
        Ok(())
    }

    /// Counts an evaluation that produced no change (tech spec §3.5).
    pub async fn count_evaluation(&self, field_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.session
            .execute_unpaged(&self.q.incr_evaluations, (field_id, now.date_naive()))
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
        let month = month_key(now);
        let day: NaiveDate = now.date_naive();

        let log = self.session.execute_unpaged(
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
        let state = self.session.execute_unpaged(
            &self.q.update_field_decision,
            (d.kind, tid, now, d.soil_moisture, d.field_id),
        );
        let counter = self
            .session
            .execute_unpaged(&self.q.incr_decisions, (d.field_id, day));
        let (a, b, c) = tokio::join!(log, state, counter);
        a?;
        b?;
        c?;

        if let Some(farmer_id) = d.farmer_id {
            self.session
                .execute_unpaged(
                    &self.q.insert_feed,
                    (
                        farmer_id,
                        tid,
                        d.field_id,
                        tid,
                        d.title.as_str(),
                        d.reason.as_str(),
                        d.confidence,
                    ),
                )
                .await?;
        }
        Ok(decision_id)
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
        self.session
            .execute_unpaged(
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
        self.session
            .execute_unpaged(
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
            .session
            .execute_unpaged(&self.q.get_commands, (field_id, month, limit))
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
        self.session
            .execute_unpaged(&self.q.incr_water, (litres, field_id, now.date_naive()))
            .await?;
        Ok(())
    }

    /// One alert sent to the farmer (a counter: never retried automatically).
    pub async fn count_alert(&self, field_id: Uuid, now: DateTime<Utc>) -> Result<()> {
        self.session
            .execute_unpaged(&self.q.incr_alerts, (field_id, now.date_naive()))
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
        );
        let rows = self
            .session
            .execute_unpaged(&self.q.get_forecast, (grid_cell,))
            .await?
            .into_rows_result()?;
        let mut newest = None;
        let mut hours = Vec::new();
        for r in rows.rows::<Row>()? {
            let (forecast_at, hour, rain_mm, temp_c, humidity, wind_kmh) = r?;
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
            self.session.execute_unpaged(
                &self.q.insert_forecast,
                (
                    grid_cell,
                    forecast_at,
                    h.hour,
                    h.rain_mm,
                    h.temp_c,
                    h.humidity,
                    h.wind_kmh,
                ),
            )
        });
        futures::future::try_join_all(writes).await?;
        Ok(())
    }

    /// The grid cells listed in one `weather_cells` shard.
    pub async fn weather_cells(&self, shard: i32) -> Result<Vec<String>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.list_cells, (shard,))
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
            .session
            .execute_unpaged(&self.q.fields_in_cell, (grid_cell,))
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
            .session
            .execute_unpaged(&self.q.get_field_devices, (field_id,))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<(Uuid, Option<String>)>()? {
            let (device_id, kind) = r?;
            out.push((device_id, kind.unwrap_or_default()));
        }
        Ok(out)
    }

    /// A field's area in hectares, from its details row.
    pub async fn field_area(&self, farm_id: Uuid, field_id: Uuid) -> Result<Option<f32>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_field_area, (farm_id, field_id))
            .await?
            .into_rows_result()?;
        Ok(rows.maybe_first_row::<(Option<f32>,)>()?.and_then(|(a,)| a))
    }

    /// Q4: a device's readings on `day` newer than `since`, newest first, as `(ts, metric, value)`.
    pub async fn readings_since(
        &self,
        device_id: Uuid,
        day: NaiveDate,
        since: DateTime<Utc>,
    ) -> Result<Vec<(DateTime<Utc>, String, f32)>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_readings_since, (device_id, day, since))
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
            .session
            .execute_unpaged(&self.q.get_water_today, (field_id, day))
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
        self.session
            .execute_unpaged(
                &self.q.update_field_observed,
                (soil_moisture, last_reading_at, field_id),
            )
            .await?;
        Ok(())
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
        );
        let rows = self
            .session
            .execute_unpaged(&self.q.get_feed, (farmer_id, limit))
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

/// The `valve_commands` month of a command: from its timeuuid, else when it was sent.
fn command_month(cmd_id: Uuid, sent_at: DateTime<Utc>) -> String {
    let t = cmd_id
        .get_timestamp()
        .and_then(|ts| {
            let (secs, nanos) = ts.to_unix();
            DateTime::from_timestamp(i64::try_from(secs).ok()?, nanos)
        })
        .unwrap_or(sent_at);
    month_key(t)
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
}
