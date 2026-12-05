# AI Farming App — Technical Specification

Version 1.0 · 2026-12-02 · Companion to *AI Farming App — Requirements Document* (FR/NFR/UC IDs refer to it)

## 1. Purpose and scope

This spec describes how v1 is built: the Rust services, the decision-loop runtime, the ScyllaDB schema and queries, the interfaces, capacity estimates and how the system is tested and operated. It covers the backend and its contracts with the mobile app and devices. Mobile UI design is out of scope.

**Design principles**

1. Every hot-path database access is a single-partition read or write with a prepared statement.
2. One long-lived async task per field; loops share memory only through ScyllaDB.
3. Back-pressure everywhere: bounded queues and capped in-flight queries, never unbounded buffering.
4. Safety rules live outside the AI models and cannot be bypassed by them.
5. p99 latency is measured on every release against loop count (NFR-06).

## 2. Components

| Service | Crate | Responsibility | Scales by |
| --- | --- | --- | --- |
| Ingest | `farm-ingest` | MQTT/HTTPS intake, validation, de-dup, write `sensor_readings`, update `device_status`, publish wake events | Stateless; MQTT shared subscriptions |
| Weather puller | `farm-ingest` (bin `weather`) | Hourly forecasts per grid cell, write `weather_by_cell`, wake affected loops on significant change | Single active instance + standby |
| Decision engine | `farm-engine` | Scheduler + one tokio task per field; models; safety guard; writes decisions | Add workers; fields re-hashed |
| Model server | `farm-models` (in-process) + external LLM service | Irrigation/fertilizer/yield models (ONNX); image model; LLM for explanations and Q&A | In-process scales with engine; LLM separately |
| API | `farm-api` | REST + SSE for app and dashboard; auth; RBAC | Stateless behind load balancer |
| Notifier | `farm-notify` | Push (FCM) and SMS, rate limiting, delivery tracking | Stateless workers |
| Load simulator | `farm-loadsim` | Synthetic fields and devices for load tests | Test only |
| Shared library | `farm-common` | Types, CQL statements, metrics, config, errors | — |

**Workspace layout**

```text
farm/
├── Cargo.toml              # [workspace]
├── crates/
│   ├── farm-common/        # domain types, db.rs (prepared statements), metrics.rs
│   ├── farm-ingest/
│   ├── farm-engine/        # scheduler.rs, field_loop.rs, safety.rs, decide/
│   ├── farm-models/        # onnx runtime wrappers, feature builders
│   ├── farm-api/
│   ├── farm-notify/
│   └── farm-loadsim/
├── schema/                 # V001__init.cql, V002__...cql
└── deploy/                 # helm charts / compose, grafana dashboards
```

**Key dependencies**

| Purpose | Crate |
| --- | --- |
| Async runtime | `tokio` (multi-thread) |
| ScyllaDB driver | `scylla` (scylla-rust-driver) |
| HTTP | `axum`, `tower`, `tower-http` |
| MQTT client | `rumqttc` |
| Internal messaging | `async-nats` (NATS JetStream for wake events) |
| Models | `ort` (ONNX Runtime) |
| Serialization | `serde`, `serde_json`, `ciborium` (CBOR for device payloads) |
| Observability | `tracing`, `tracing-subscriber`, `metrics`, `metrics-exporter-prometheus` |
| Errors | `thiserror`, `anyhow` (binaries only) |

## 3. Decision loop design

### 3.1 Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Observe: wake event or timer (15 min)
    Observe --> Recall: read field_state, last 24 h readings, weather
    Recall --> Decide: build features, run model
    Decide --> Guard: proposed action
    Guard --> Act: allowed
    Guard --> Log: blocked (reason logged)
    Act --> Log: valve command / recommendation / alert
    Log --> Remember: write field_state, decision_log, counters, feed
    Remember --> Idle
```

### 3.2 Scheduling

- Fields are assigned to engine workers by **consistent hashing** (rendezvous hashing over the live worker set, 128 virtual nodes per worker). Worker membership is tracked in NATS KV with a 10 s heartbeat.
- When membership changes, each worker computes its new field set, stops loops it no longer owns (after finishing the current iteration) and starts new ones. A field is owned by exactly one worker; a 15 s hand-over grace period prevents double ownership.
- No lightweight transactions (LWT) on the hot path. LWT needs extra round trips (Paxos) and would add latency to every iteration.

### 3.3 Wake events

- Ingest publishes `wake.<shard>` on NATS (`shard = hash(field_id) % 1024`) with `{field_id, reason, ts}`. The API publishes the same event when a farmer enters a reading by hand; if NATS is down the reading is still stored and the 15-minute timer picks it up.
- Workers subscribe to the shards they own. Events for the same field are **coalesced**: if a loop is busy, further wakes only set a "dirty" flag, so a burst of 10 readings causes one extra iteration, not 10.
- A timer wakes every loop at least every 15 minutes, so a lost event delays a decision but never drops it.

### 3.4 Loop skeleton (Rust)

```rust
use std::{sync::Arc, time::{Duration, Instant}};
use tokio::sync::{mpsc, Semaphore};
use uuid::Uuid;

pub struct Ctx {
    pub store: farm_common::db::Store,        // prepared statements on a shared Session
    pub models: farm_models::Models,
    pub safety: crate::safety::Guard,
    pub notify: crate::notify::Client,
    pub db_permits: Arc<Semaphore>,           // caps in-flight queries per worker
}

pub enum Wake { Data, Weather, Timer, Feedback }

pub async fn run_field_loop(field_id: Uuid, mut wake: mpsc::Receiver<Wake>, ctx: Arc<Ctx>) {
    let mut timer = tokio::time::interval(Duration::from_secs(15 * 60));
    loop {
        let reason = tokio::select! {
            msg = wake.recv() => match msg { Some(w) => w, None => break },  // channel closed: field handed over
            _ = timer.tick() => Wake::Timer,
        };
        // Coalesce: drain anything that queued while we were busy.
        while wake.try_recv().is_ok() {}

        let started = Instant::now();
        if let Err(e) = iterate(field_id, reason, &ctx).await {
            tracing::warn!(%field_id, error = %e, "loop iteration failed");
            metrics::counter!("loop_errors_total").increment(1);
        }
        metrics::histogram!("loop_iteration_seconds").record(started.elapsed().as_secs_f64());
    }
}

async fn iterate(field_id: Uuid, reason: Wake, ctx: &Ctx) -> anyhow::Result<()> {
    let _permit = ctx.db_permits.acquire().await?;
    // Observe + Recall: independent single-partition reads, issued concurrently.
    let (state, readings, weather) = tokio::try_join!(
        ctx.store.field_state(field_id),
        ctx.store.readings_last_24h(field_id),
        ctx.store.weather_for_field(field_id),
    )?;
    // Decide
    let proposal = ctx.models.decide(&state, &readings, &weather, reason)?;
    // Guard: hard limits that the model cannot override (NFR-13)
    let verdict = ctx.safety.check(&state, &weather, &proposal);
    // Act
    if verdict.allowed() && proposal.changes(&state) {
        ctx.notify.send(&state, &proposal).await?;
    }
    // Remember: writes issued concurrently
    ctx.store.record_decision(field_id, &state, &proposal, &verdict).await?;
    Ok(())
}
```

### 3.4.1 Working memory

Each loop keeps its last 24 h of soil moisture in process memory, one point per 15 minutes (the newest reading in each). An iteration reads only what is newer than the last reading it saw (Q4 with `ts > since`), usually one row per device, instead of a day of readings. A new loop (start-up or hand-over) reads the full 24 h once. The field's soil devices and area (Q15) are re-read hourly. ScyllaDB stays the source of truth: the newest reading is written back to `field_state` (Q6), so the guard's stale-data rule and the app see what the loop saw.

### 3.5 What counts as a decision

Each iteration is an **evaluation**. When an evaluation produces a new recommendation, an alert, a device command or a safety block, it is a **decision**: it is written to `decision_log` in full (NFR-12). Evaluations with no change are only counted (`field_counters.evaluations`). This keeps the decision log about 20× smaller (see §8.4).

**Farmer feedback (FR-10).** `POST /v1/decisions/{decision_id}/feedback` stores the answer with the decision (Q12: `feedback`, `feedback_note`, `feedback_by`, `feedback_at`) and sets the feed item's status. Answering the field's latest decision also changes its hold (`field_state.hold_kind`, `hold_until`, `hold_repeat`):

| Answer | Hold | When the advice comes back |
| --- | --- | --- |
| reject | that kind of advice, 12 h | only when the advice changes after the hold ends |
| snooze | that kind of advice, 2 h | when the hold ends, if the model still proposes it |
| accept | lifts a hold on that kind | — |

**Notifications (FR-12).** A recorded decision is handed to `farm-notify`, which delivers it in the background so a slow gateway never holds up a loop:

- push (FCM HTTP v1) to every phone the farmer registered;
- SMS (Twilio) too when the alert is severe, the app has not fetched the feed for 6 hours (`users.last_sync_at`), there is no push token, or every push failed;
- at most `NOTIFY_MAX_PER_HOUR` (6) normal notifications per farmer per hour, counted in `notifications_by_farmer` (30-day TTL). Over the limit a notification is dropped; the advice is still in the feed. Severe alerts (a valve that does not answer) are always sent;
- a push token belongs to the last user who registered it (`push_token_owner`, V009): registering a token another user holds takes it from them, so a phone signed out with an expired session (which cannot remove its token) stops getting that user's notifications once someone else signs in on it;
- each delivered notification is recorded with its kind (`advice`, `valve` or `weather`), field, title and body (V011). `GET /v1/alerts` lists the last 7 days of them, newest first, reading one day's partition at a time. The app's Alerts list shows the ones that are not advice, since advice is in the feed already;
- FCM's "unregistered" answer deletes the token. Metrics: `notifications_total{channel}`, `notifications_dropped_total{reason}`, `notification_errors_total{channel}`.

While a hold is on, the loop counts a proposal of that kind as an evaluation and does not record it, notify or command a valve, even on a Feedback wake. An answer to an older decision is stored but leaves the hold alone. A decision's `month` is taken from its timeuuid, so the API finds the decision's partition from the id alone.

**Agronomist review (FR-15).** A decision joins its farm's review queue (`review_by_farm`, V012, 14-day TTL) when:

- the loop recorded watering advice it did not carry out itself (not automated) with confidence under 0.7 (`REVIEW_BELOW`), `why = low_confidence`; or
- the farmer rejected it with a note, `why = farmer_reported`, with the note.

`GET /v1/review-queue` merges the queues of the farms the agronomist advises (`advised_farms`), newest first. `POST /v1/decisions/{decision_id}/override` records the answer in `decision_overrides` (2-year TTL) and takes the decision off the queue:

- `approve` leaves the farmer's advice as it is;
- `change` replaces the feed item's title with the agronomist's advice (at most 300 characters; the title shows the first 60) and its reason with their note, or "Your agronomist changed this advice." The item's action becomes `agronomist` and its litres are cleared, so the app shows it as the agronomist's advice and offers no watering. The update keeps the feed item's remaining TTL.

The override does not change `decision_log`, which stays the record of what the AI decided (NFR-12). Metric: `overrides_total{action}`.

### 3.6 Safety guard rules (v1)

| Rule | Check | On fail |
| --- | --- | --- |
| Daily water cap | `water_litres_today + proposal.litres ≤ field.max_litres_day` | Block, alert farmer |
| Stale data | Newest reading < 30 min old before any valve command | Block command, advise only |
| Rain forecast | No irrigation if ≥ 10 mm rain forecast in next 12 h (configurable) | Downgrade to "wait" |
| No spraying in rain/wind | Rain > 0 or wind > 15 km/h in next 6 h | Block spray advice |
| Confidence floor | Automation only if `confidence ≥ field.auto_threshold` (default 0.85) | Advise only |
| Opt-in | Automation only if `field.automation_enabled` | Advise only |
| Valve present | Automation only if the field has a valve (`devices_by_field.kind = 'valve'`) | Advise only (`no_valve`) |

### 3.7 Valve commands (FR-11)

When the guard allows automation, the loop records the decision and then sends a command to the field's valve with `cmd_id` = `decision_id`, so one decision waters at most once (§6.1).

- The command is stored in `valve_commands` as `sent`, then published on `.../command` with `expires_at` = now + 1 h.
- No ack: the same command is sent again every 15 s. After 60 s with no ack the command is marked `no_ack` and the farmer is alerted. The engine keeps listening until `expires_at`, so a late `done` is still recorded.
- `done`: the delivered litres (or the litres asked, if the valve does not measure) are added to `field_counters.water_litres`, which the daily water cap reads, and `actions_taken` goes up by one.
- `failed` or `expired`: recorded, and the farmer is alerted. Partial deliveries still count towards the cap.
- Every engine worker subscribes to all acks (`farm/+/device/+/ack`) and handles only the commands it sent; an ack from a device other than the one commanded is ignored. Pending commands live in the worker's memory, so a restart mid-command leaves its row `sent`.

### 3.8 Outbreak regions (FR-15)

Pest and disease outbreaks are shared by **region**: the whole-degree square a field's weather cell is in (`farm_common::grid::region_of`, e.g. `11:104` for cell `115:1049`; about 110 km across). The region is computed from the cell, so nothing new is stored per field; `field_state.region_id` is not used.

- **Writing.** An agronomist records an outbreak they confirmed on a field they advise (`POST /v1/fields/{field_id}/outbreaks`): `outbreaks_by_region` keyed by region and ISO week (`2026-W49`), with the field's cell and crop, `source = agronomist`, confidence 1 and who reported it (V013, V015). Leaf-photo detection (UC-2) will write the same rows with `source = photo` and the model's confidence.
- **The map.** `GET /v1/outbreaks?weeks=4` reads, for each region the agronomist's fields are in, the last 1–12 weeks (one partition per region and week, Q10). Reports on farms the agronomist advises come with the field, farm and note, at the field's middle. Others are placed at the middle of their 0.1° cell (about 11 km) with no field, farm or note, so the map does not show where another farmer's field is.
- **Sharing between loops (card #30).** After a report, farm-api wakes the loop of every field in the region (its 100 cells, Q13) with `reason = outbreak`; each loop also reads its region hourly, in case a wake is lost. A loop reads this week and last (Q10, `farm_common::outbreak::warnings`) and warns its farmer of a pest reported in the last 14 days **on the same crop** ("Brown planthopper reported nearby", or "found on your field"), with the distance to the nearest report and a line to ask their agronomist before spraying. It is a feed item with action `outbreak` and a normal-severity notification, recorded like a weather alert (`decision_log.kind = outbreak_alert`, model `outbreak-alerts@1.0.0`); it is not the field's advice and leaves `last_decision` alone.
- **Once per pest.** `field_state.outbreak_alerts` (V015) holds, per pest (lower case), when the farmer was warned. The same pest is warned about again only for a report more than 14 days after that warning.
- **Not yet.** Outbreaks do not change the irrigation advice (a pest risk score is part of the pest loop, UC-2), reports from before V015 have no crop and warn nobody, and a field near a region's edge does not see the region next to it.

### 3.9 Severe weather (UC-4)

Severe weather is read from each cell's forecast (`farm_common::weather::severe`), over the next 48 hours, one alert per kind:

| Kind | Severe when (any hour in the next 48 h) |
| --- | --- |
| `storm` | wind ≥ 50 km/h, or a thunderstorm (WMO code 95, 96 or 99; 96 and 99 with hail) |
| `heavy_rain` | ≥ 50 mm in any 24 hours, or ≥ 20 mm in one hour |
| `heat` | ≥ 38 °C |

1. **Fan-out.** When a new forecast brings a kind of severe weather the cell's previous forecast did not have, the weather puller wakes the loops of every field in the cell (Q13, `wake.<shard>`, reason `weather`) at once instead of waiting for their 15-minute timer.
2. **Each loop** checks its forecast every iteration, before and apart from its advice. For severe weather its farmer has not been told about, it records a `weather_alert` decision (`decision_log`, `model_version` `weather-alerts@1.0.0`, `guard_result` `not_an_action`), puts it in the feed (action `weather`), counts it in `field_counters.alerts_sent`, and sends a **severe** notification (kind `weather`: push and SMS, never rate-limited, §3.5). It does not change `last_decision`, so the field's advice goes on as before.
3. **Once per event.** `field_state.weather_alerts` (V014) holds, per kind, when the event the farmer was told about ends. The same storm still forecast an hour later is not told again; a storm forecast to start after that one ended is.
4. **The message** (`farm_models::weather::advise`) names what is coming and when ("Storm and heavy rain in 5 h"), its peak (mm in 24 h, km/h, °C) and what to do for the field's crop: stop watering and open outlets before heavy rain, tie down covers and stay out of the field in lightning, keep 3–5 cm of water in a rice paddy in extreme heat, no spraying or fertilising. Confidence falls with lead time: 0.9 within 12 h, 0.8 within 24 h, 0.7 after.

`weather_alert_seconds` measures UC-4's 60 s: from the forecast being stored to the alert handed to the notifier, on the puller's wake. `weather_alerts_total{kind}` counts alerts. Not yet: the alert text is English only (the app shows the server's title), and an event that gets worse is not told again.

## 4. Data model (CQL)

The tables below are applied by `farm-migrate` from `schema/V###__name.cql` (see `schema/README.md`). Migration files name tables without a keyspace; they are applied inside `SCYLLA_KEYSPACE`. Each applied file is recorded in `schema_migrations` with its checksum, and every service refuses to start if a migration is missing.

Keyspace and replication (created by farm-migrate from `SCYLLA_REPLICATION`):

```sql
CREATE KEYSPACE farm WITH replication = {
  'class': 'NetworkTopologyStrategy', 'dc1': 3
} AND tablets = {'enabled': false};   -- counter tables need vnodes on ScyllaDB 2025.1; revisit on upgrade
```

### 4.1 Hot-path tables

```sql
-- Loop working memory: single-row partition, read and written every iteration.
CREATE TABLE farm.field_state (
  field_id           uuid PRIMARY KEY,
  farm_id            uuid,
  farmer_id          uuid,
  crop               text,
  stage              text,
  grid_cell          text,          -- weather lookup key: '<floor(lat×10)>:<floor(lon×10)>', e.g. '115:1049'
  region_id          text,
  soil_moisture      float,
  last_reading_at    timestamp,
  last_decision      text,
  last_decision_id   timeuuid,
  last_decided_at    timestamp,
  automation_enabled boolean,
  auto_threshold     float,
  max_litres_day     float,
  thresholds         map<text, float>,
  model_version      text,
  hold_kind          text,          -- advice held back after reject / snooze (§3.5, V006)
  hold_until         timestamp,
  hold_repeat        boolean,       -- snooze: give the advice again when the hold ends
  weather_alerts     map<text, timestamp>  -- severe weather told: kind -> event end (§3.9, V014)
  outbreak_alerts    map<text, timestamp>  -- pests warned about: pest -> when (§3.8, V015)
);

-- Raw sensor time series. Day bucket bounds partition size (§8.5).
CREATE TABLE farm.sensor_readings (
  device_id uuid,
  day       date,
  ts        timestamp,
  metric    text,
  value     float,
  PRIMARY KEY ((device_id, day), ts, metric)
) WITH CLUSTERING ORDER BY (ts DESC, metric ASC)
  AND default_time_to_live = 7776000          -- 90 days (launch); 30 days at 100k fields, see §8.4
  AND compaction = {'class': 'TimeWindowCompactionStrategy',
                    'compaction_window_unit': 'DAYS',
                    'compaction_window_size': 2}  -- TTL / window ≤ 50 (twcs_max_window_count); 1 day at 30-day TTL
  AND gc_grace_seconds = 86400;

-- Hourly rollups for long-term history and model training.
CREATE TABLE farm.sensor_hourly (
  device_id uuid,
  month     text,                              -- '2026-12'
  hour      timestamp,
  metric    text,
  min_v float, max_v float, avg_v float, n int,
  PRIMARY KEY ((device_id, month), hour, metric)
) WITH CLUSTERING ORDER BY (hour DESC, metric ASC)
  AND default_time_to_live = 63072000;        -- 2 years

-- Which devices belong to a field (read once when a loop starts, cached).
CREATE TABLE farm.devices_by_field (
  field_id  uuid,
  device_id uuid,
  kind      text,                              -- 'soil', 'weather', 'valve'
  PRIMARY KEY (field_id, device_id)
);

-- Append-only decision audit log (NFR-12).
CREATE TABLE farm.decision_log (
  field_id      uuid,
  month         text,
  decision_id   timeuuid,
  kind          text,                          -- irrigate, wait, alert, spray, fertilize, blocked
  inputs        text,                          -- JSON snapshot of features
  output        text,                          -- JSON proposal
  confidence    float,
  model_version text,
  guard_result  text,
  feedback      text,                          -- accept | reject | snooze (set later)
  feedback_note text,                          -- the farmer's note, at most 500 characters (V006)
  feedback_by   uuid,
  feedback_at   timestamp,
  PRIMARY KEY ((field_id, month), decision_id)
) WITH CLUSTERING ORDER BY (decision_id DESC)
  AND default_time_to_live = 63072000;        -- 2 years

-- Incremental metrics without read-before-write.
CREATE TABLE farm.field_counters (
  field_id      uuid,
  day           date,
  evaluations   counter,
  decisions     counter,
  water_litres  counter,                       -- litres, integer
  alerts_sent   counter,
  actions_taken counter,
  PRIMARY KEY ((field_id, day))
);

-- App feed: denormalized, one partition per farmer.
CREATE TABLE farm.feed_by_farmer (
  farmer_id   uuid,
  created_at  timeuuid,
  field_id    uuid,
  decision_id timeuuid,
  title       text,
  reason      text,
  confidence  float,
  status      text,                            -- new | accepted | rejected | snoozed
  action      text,                            -- irrigate | auto | wait (V008): the app's icon
  litres      float,
  PRIMARY KEY (farmer_id, created_at)
) WITH CLUSTERING ORDER BY (created_at DESC)
  AND default_time_to_live = 7776000;         -- 90 days

-- Weather per grid cell (about 0.1°), shared by all fields in the cell.
CREATE TABLE farm.weather_by_cell (
  grid_cell   text,
  forecast_at timestamp,
  hour        timestamp,
  rain_mm float, temp_c float, humidity float, wind_kmh float,
  weather_code smallint,                         -- WMO code from Open-Meteo (V010); empty before V010
  PRIMARY KEY ((grid_cell), forecast_at, hour)
) WITH CLUSTERING ORDER BY (forecast_at DESC, hour ASC)
  AND default_time_to_live = 604800;          -- 7 days

-- Cross-loop shared memory: outbreaks reported in a region this week.
CREATE TABLE farm.outbreaks_by_region (
  region_id   text,
  week        text,                            -- '2026-W49'
  reported_at timeuuid,
  field_id    uuid,
  pest        text,
  crop        text,                            -- the field's crop: who is warned (V015)
  confidence  float,
  grid_cell   text,                            -- the field's 0.1° cell (V013)
  source      text,                            -- 'agronomist' | 'photo'
  reported_by uuid,
  note        text,                            -- shown only to the farm's agronomists
  PRIMARY KEY ((region_id, week), reported_at)
) WITH CLUSTERING ORDER BY (reported_at DESC)
  AND default_time_to_live = 7776000;
```

### 4.2 Reference tables (low traffic)

```sql
CREATE TABLE farm.users (user_id uuid PRIMARY KEY, phone text, name text, role text, lang text, created_at timestamp);
CREATE TABLE farm.users_by_phone (phone text PRIMARY KEY, user_id uuid);
CREATE TABLE farm.farms_by_owner (owner_id uuid, farm_id uuid, name text, PRIMARY KEY (owner_id, farm_id));
CREATE TABLE farm.fields_by_farm (farm_id uuid, field_id uuid, name text, crop text, area_ha float, boundary text, PRIMARY KEY (farm_id, field_id));
CREATE TABLE farm.devices (device_id uuid PRIMARY KEY, field_id uuid, kind text, key_hash text, created_at timestamp);
CREATE TABLE farm.device_status (device_id uuid PRIMARY KEY, last_seen timestamp, battery float, firmware text);
CREATE TABLE farm.fields_by_cell (grid_cell text, field_id uuid, PRIMARY KEY (grid_cell, field_id));   -- weather fan-out (UC-4)
CREATE TABLE farm.weather_cells (shard int, grid_cell text, PRIMARY KEY (shard, grid_cell));          -- cells the weather puller pulls; 16 shards
CREATE TABLE farm.advised_farms (agronomist_id uuid, farm_id uuid, PRIMARY KEY (agronomist_id, farm_id));
CREATE TABLE farm.valve_commands (field_id uuid, month text, cmd_id timeuuid, device_id uuid, litres float, status text,
  attempts int, sent_at timestamp, expires_at timestamp, acked_at timestamp, litres_delivered float,
  PRIMARY KEY ((field_id, month), cmd_id)) WITH CLUSTERING ORDER BY (cmd_id DESC);          -- FR-11, TTL 2 years
CREATE TABLE farm.review_by_farm (farm_id uuid, decision_id timeuuid, field_id uuid, farmer_id uuid, why text, note text,
  title text, reason text, confidence float, PRIMARY KEY (farm_id, decision_id))
  WITH CLUSTERING ORDER BY (decision_id DESC);                                               -- FR-15 queue, TTL 14 days
CREATE TABLE farm.decision_overrides (field_id uuid, decision_id timeuuid, agronomist_id uuid, action text, advice text,
  note text, at timestamp, PRIMARY KEY (field_id, decision_id));                             -- FR-15, TTL 2 years
```

### 4.3 Modeling rules

- Every query names a full partition key. No `ALLOW FILTERING`, no secondary indexes or materialized views on hot paths; a new access pattern gets a new table written by the application.
- Time series are bucketed (day, month, week) so no partition grows without bound.
- Counters live in their own table (CQL does not allow mixing counter and normal columns). Counter updates are not idempotent: the driver must not retry them automatically on timeout. Counters are for dashboards, never billing.
- Multi-table writes for one decision are sent concurrently, not as a logged batch. If a write fails, the loop retries the iteration; all non-counter writes are idempotent (same `decision_id`).

## 5. Query catalog

| # | Used by | Query | Partition | CL | Target p99 |
| --- | --- | --- | --- | --- | --- |
| Q1 | Ingest | `INSERT INTO sensor_readings (...) VALUES (...)` | device_id, day | LOCAL_QUORUM | < 3 ms |
| Q2 | Ingest | `UPDATE device_status SET last_seen=?, battery=? WHERE device_id=?` | device_id | LOCAL_ONE | < 3 ms |
| Q3 | Loop | `SELECT * FROM field_state WHERE field_id=?` | field_id | LOCAL_QUORUM | < 5 ms |
| Q4 | Loop | `SELECT ts, metric, value FROM sensor_readings WHERE device_id=? AND day=? AND ts > ?` (today + yesterday, per device) | device_id, day | LOCAL_ONE | < 5 ms |
| Q5 | Loop | `SELECT * FROM weather_by_cell WHERE grid_cell=? LIMIT 48` | grid_cell | LOCAL_ONE | < 5 ms |
| Q6 | Loop | `UPDATE field_state SET ... WHERE field_id=?` | field_id | LOCAL_QUORUM | < 3 ms |
| Q7 | Loop | `INSERT INTO decision_log (...)` | field_id, month | LOCAL_QUORUM | < 3 ms |
| Q8 | Loop | `UPDATE field_counters SET evaluations = evaluations + 1 ... WHERE field_id=? AND day=?` | field_id, day | LOCAL_QUORUM | < 3 ms |
| Q9 | Loop | `INSERT INTO feed_by_farmer (...)` | farmer_id | LOCAL_QUORUM | < 3 ms |
| Q10 | API (map), loop (outbreak warnings) | `SELECT ... FROM outbreaks_by_region WHERE region_id=? AND week=? LIMIT 200`, per region and week: the map's 1–12 weeks, a loop's 2 weeks hourly or on an outbreak wake (§3.8); written by `INSERT INTO outbreaks_by_region (...)` at LOCAL_QUORUM | region_id, week | LOCAL_ONE | < 5 ms |
| Q11 | API | `SELECT * FROM feed_by_farmer WHERE farmer_id=? LIMIT 20` (paged) | farmer_id | LOCAL_ONE | < 5 ms |
| Q12 | API | `UPDATE decision_log USING TTL ? SET feedback=?, ... WHERE field_id=? AND month=? AND decision_id=?`, `UPDATE feed_by_farmer USING TTL ? SET status=? WHERE farmer_id=? AND created_at=?`, and the field's hold in `field_state`. The TTL is what the row has left, so the answer does not outlive it | field_id, month / farmer_id / field_id | LOCAL_QUORUM | < 3 ms |
| Q17 | API | `SELECT field_id, decision_id, title, reason, status FROM feed_by_farmer WHERE farmer_id=? AND created_at=?`, then `SELECT ... FROM decision_log WHERE field_id=? AND month=? AND decision_id=?` and Q4 for the field's soil sensors and manual readings (decision detail) | farmer_id / field_id, month / device_id, day | LOCAL_ONE | < 5 ms |
| Q18 | API | `SELECT ... FROM decision_log WHERE field_id=? AND month=? LIMIT ?` for this month, then the last (a field's history) | field_id, month | LOCAL_ONE | < 5 ms |
| Q13 | Weather and outbreak fan-out | `SELECT field_id FROM fields_by_cell WHERE grid_cell=?`, when the forecast changes or brings severe weather (§3.9), and for each of a region's 100 cells when an outbreak is reported (§3.8) | grid_cell | LOCAL_ONE | < 5 ms |
| Q14 | Weather puller | `SELECT grid_cell FROM weather_cells WHERE shard=?` (16 shards, hourly) | shard | LOCAL_ONE | < 5 ms |
| Q15 | Loop (hourly) | `SELECT device_id, kind FROM devices_by_field WHERE field_id=?` and `SELECT area_ha FROM fields_by_farm WHERE farm_id=? AND field_id=?` | field_id / farm_id | LOCAL_ONE | < 5 ms |
| Q16 | Loop | `SELECT water_litres FROM field_counters WHERE field_id=? AND day=?` (daily water cap) | field_id, day | LOCAL_QUORUM | < 5 ms |
| Q17 | Valve path | `INSERT INTO valve_commands (...)`, then `UPDATE valve_commands SET status=?, ... WHERE field_id=? AND month=? AND cmd_id=?` on ack or timeout | field_id, month | LOCAL_QUORUM | < 3 ms |
| Q18 | Valve path | `UPDATE field_counters SET water_litres = water_litres + ?, actions_taken = actions_taken + 1 ...` on `done`; `alerts_sent + 1` on an alert | field_id, day | LOCAL_QUORUM | < 3 ms |
| Q19 | Loop, API | `INSERT INTO review_by_farm (...)` (unsure advice, or a farmer's reject with a note) | farm_id | LOCAL_QUORUM | < 3 ms |
| Q20 | API | `SELECT farm_id FROM advised_farms WHERE agronomist_id=?`, then `SELECT ... FROM review_by_farm WHERE farm_id=? LIMIT ?` per farm (review queue) | agronomist_id / farm_id | LOCAL_ONE | < 5 ms |
| Q21 | API | `INSERT INTO decision_overrides (...)`, `DELETE FROM review_by_farm WHERE farm_id=? AND decision_id=?` and, for a change, `UPDATE feed_by_farmer USING TTL ? SET title=?, reason=?, action='agronomist', litres=null ...` | field_id / farm_id / farmer_id | LOCAL_QUORUM | < 3 ms |

Driver settings: token-aware + shard-aware load balancing, prepared statements cached at startup, speculative execution for idempotent reads only (after 10 ms), per-request timeout 200 ms, connection pool per shard.

## 6. Interfaces

### 6.1 Device MQTT topics

| Topic | Direction | QoS | Payload (CBOR or JSON) |
| --- | --- | --- | --- |
| `farm/{farm_id}/device/{device_id}/reading` | device → cloud | 1 | `{"ts": 1764633600, "m": {"soil_moisture": 18.2, "soil_temp": 27.1}, "bat": 3.71, "seq": 1042}` |
| `farm/{farm_id}/device/{device_id}/command` | cloud → valve | 1 | `{"cmd_id": "<uuid>", "action": "open", "litres": 1200, "expires_at": 1764637200}` |
| `farm/{farm_id}/device/{device_id}/ack` | valve → cloud | 1 | `{"cmd_id": "<uuid>", "status": "done", "litres_delivered": 1185}` |

- Devices authenticate with per-device credentials (mTLS cert or key); the broker ACL lets a device publish only under its own topic.
- Each device carries a QR label with its id and kind, which the app scans to pair it: JSON `{"device_id": "<uuid>", "kind": "soil|valve|weather"}`, or `aifarming://device/<uuid>?kind=<kind>`. A label with only the bare id also works; the farmer then picks the kind.
- De-duplication key: `(device_id, ts)`; `seq` detects gaps.
- Gateways buffer up to 72 h of readings when offline and replay in order.
- Commands carry `cmd_id` (idempotency) and `expires_at`; a valve ignores expired commands.

### 6.2 REST API (v1)

| Method | Path | Purpose | Roles |
| --- | --- | --- | --- |
| POST | `/v1/auth/otp` | Send OTP to phone | public |
| POST | `/v1/auth/verify` | Verify OTP, return JWT (15 min) + refresh token | public |
| POST | `/v1/auth/refresh` | Swap a refresh token (single use, 30 days) for a new JWT + refresh token | public |
| GET / POST | `/v1/farms` | List / create farms | farmer, manager |
| GET / POST | `/v1/farms/{farm_id}/fields` | List / create fields | farmer, manager |
| PATCH | `/v1/fields/{field_id}` | Update crop, stage, thresholds, automation opt-in (needs `max_litres_day` > 0) | farmer, manager |
| GET / POST | `/v1/fields/{field_id}/devices` | List devices with last-seen and battery / pair a device (QR code); the device key is returned once | farmer, manager |
| POST | `/v1/fields/{field_id}/readings` | Soil moisture measured by hand (`soil_moisture` 0–100, optional `measured_at` up to 7 days old), for a field without a sensor. Stored under a per-field manual device id and wakes the field's loop | farmer, manager |
| GET | `/v1/fields/{field_id}/state` | Current state + last decision | farmer, manager, agronomist |
| GET | `/v1/fields/{field_id}/weather` | The app's weather card from the field's cell forecast (Q5): the hour in progress (temperature, condition from the WMO code, humidity, wind), hours until rain (≥ 0.5 mm in an hour) and whole dry days. 404 `no_forecast` when the cell has none, or it has run out | farmer, manager, agronomist |
| POST | `/v1/fields/{field_id}/readings` | Manual reading (no sensor) | farmer |
| GET | `/v1/feed?cursor=` | Recommendations feed (paged, < 50 KB). Fetching it marks the app as synced | farmer, manager |
| GET | `/v1/alerts?limit=30` | The caller's notifications of the last 7 days, newest first (kind, severity, field, title, body, channels) | farmer, manager |
| POST / DELETE | `/v1/push-tokens`, `/v1/push-tokens/{token}` | Register (or renew) / remove this phone's FCM token: at sign-in and every start / at sign-out. Registering takes the token from any other user | farmer, manager, agronomist |
| GET | `/v1/decisions/{decision_id}` | A decision from the caller's feed: action, litres, reason, the safety checks it passed (the guard runs them in a fixed order and stores the one that stopped it), rain and water used, the field's target band and hourly soil moisture for the 24 h before it | farmer, manager |
| GET | `/v1/fields/{field_id}/decisions?limit=` | A field's decisions from this month and the last, newest first (limit ≤ 50) | farmer, manager, agronomist |
| POST | `/v1/decisions/{decision_id}/feedback` | `{"action": "accept" \| "reject" \| "snooze", "note": "..."}` | farmer, manager |
| GET | `/v1/advised-farms` | The farms the agronomist advises, by name, with their fields (name, crop, location: the middle of the boundary) | agronomist |
| GET | `/v1/review-queue?limit=50` | Decisions waiting for review on those farms, newest first (limit 1–100): why (`low_confidence` \| `farmer_reported`), the farmer's note, title, reason, confidence, farm, field and crop | agronomist |
| GET | `/v1/outbreaks?weeks=4` | Outbreaks in the regions of the agronomist's fields, last 1–12 weeks, newest first (§3.8): pest, confidence, source, week, location; field, farm and note only on farms they advise. Also the regions read | agronomist |
| POST | `/v1/fields/{field_id}/outbreaks` | `{"pest": "...", "note": "..."}` (pest ≤ 80, note ≤ 500): an outbreak the agronomist confirmed on a field they advise. 422 `no_location` for a field without a boundary | agronomist |
| POST | `/v1/decisions/{decision_id}/override` | `{"field_id": "...", "action": "approve" \| "change", "advice": "...", "note": "..."}`. `change` needs `advice` (≤ 300) and replaces the farmer's feed item; `note` ≤ 500. 404 when the agronomist does not advise the field or the decision is not in its log | agronomist |
| POST | `/v1/fields/{field_id}/photos` | Leaf photo → 202 + job id; result via push and `/v1/jobs/{id}` | farmer |
| POST | `/v1/assistant/messages` | Q&A, streamed as Server-Sent Events | farmer, manager |
| GET | `/v1/farms/{farm_id}/export` | Data export (NFR-11) | owner |
| DELETE | `/v1/farms/{farm_id}` | Deletion request (NFR-11) | owner |

Conventions: JSON, `snake_case`, ISO 8601 UTC timestamps, cursor pagination, `Idempotency-Key` header on POSTs, errors as `{"error": {"code": "...", "message": "..."}}`, gzip on responses.

**Offline (FR-17, NFR-09).** The app keeps the last feed, the last state of each field the farmer opened, and a queue of answers given offline. It shows saved data with the time it was saved and sends the queue in order when it is back online. Only the latest answer to each decision is queued. All of it is per farmer and deleted on sign-out. Payloads stay under 50 KB before gzip: feed titles are cut to 60 characters and reasons to 160 when written (the decision log keeps the full reason), so a full page of 50 items is about 46 KB even in Khmer. A unit test checks this.

## 7. AI and model integration

| Model | Type | Runs | Input | Output | Latency budget (p99) |
| --- | --- | --- | --- | --- | --- |
| Irrigation | Gradient-boosted trees → ONNX | In-process | Moisture series, crop stage, soil type, 72 h forecast | Action, litres, confidence | 20 ms |
| Fertilizer | Rules + regression → ONNX | In-process | Crop stage, soil test, history | Product, amount, timing | 50 ms |
| Yield | Regression → ONNX | Nightly batch | Season history, weather | Yield range, harvest window | n/a (batch) |
| Pest/disease | Image classifier (e.g. MobileNet/EfficientNet) | GPU or CPU service | Leaf photo (≤ 1 MP) | Top-3 labels + confidence | 3 s |
| Explanations + Q&A | LLM | External service | Decision + field context (retrieved from ScyllaDB) | Plain-language text | First token 1.5 s |

- **Irrigation v1 is rules (`irrigation-rules@1.0.0`, `farm-models`)** until pilot data exists to train the ONNX model; it stays as the fallback afterwards.
  - **Stage:** from the planting date and the crop's calendar (rice, maize, chili, vegetables, cassava; other crops get one "growing" stage). Without a planting date, the stored stage label is used.
  - **Target band and root depth:** per crop and stage, for a loam (`agronomy.rs`). Soil type scales the band: sand ×0.7, sandy loam ×0.85, silt ×1.05, clay loam ×1.1, clay ×1.2. A field's `moisture_low` / `moisture_high` thresholds override the table.
  - **Decision:** wait when moisture is at or above the low end of the band, when ≥ 10 mm of rain is forecast in 12 h, or when the effective rain in the next 24 h (80% of the forecast) refills the root zone. Otherwise water.
  - **Amount:** refill to the top of the band over the root zone, minus effective rain, at 80% application efficiency. For example, rice at tillering at 18% on 2 ha needs (35 − 18)% × 200 mm = 34 mm, which is 42.5 mm applied, or 850,000 L.
  - **Confidence:** 0.75 base; +0.1 when ≥ 3 readings all fall; −0.15 on a single reading; +0.05 with ≥ 24 h of forecast; +0.05 when ≥ 5 points under the band; clamped to 0.5–0.95.
  - **Decision log:** each decision's inputs record the stage and band used (`stage`, `target_low`, `target_high`), and the advice detail route shows that band.
- Models are trained offline; artifacts are versioned (`irrigation@1.3.0`) and loaded at engine start. `model_version` is stored with every decision.
- Rollout: canary on 5% of fields per region (FR-18), compare acceptance rate and water use against the previous version for 7 days.
- The LLM never issues device commands or changes decisions; it only explains them and answers questions. Its context is limited to the asking farmer's own fields.
- Fallback: if a model fails or times out, the loop uses the rule-based baseline and marks the decision `fallback=true`.

## 8. Capacity calculations

All figures are planning estimates under the assumptions below; the Phase 2 and Phase 5 load tests replace them with measured numbers.

### 8.1 Assumptions

| Parameter | Launch | 12 months |
| --- | --- | --- |
| Active fields (loops) | 10,000 | 100,000 |
| Devices per field | 3 | 3 |
| Metrics per reading | 4 | 4 |
| Reading interval | 60 s | 60 s |
| Loop evaluations per field | 1 per minute (coalesced) | 1 per minute |
| Share of evaluations that become decisions | 5% | 5% |
| Stored row size (sensor) | ~100 B | ~100 B |
| Stored row size (decision) | ~500 B | ~500 B |
| Compression ratio (LZ4) | ~2.5× | ~2.5× |

### 8.2 Write and read rates

Sensor writes = fields × devices × metrics ÷ interval

- Launch: 10,000 × 3 × 4 ÷ 60 = **2,000 rows/s**
- 12 months: 100,000 × 3 × 4 ÷ 60 = **20,000 rows/s** (matches NFR-05), 3× burst = 60,000 rows/s

Loop evaluations = fields ÷ 60 s

- Launch: **167/s** · 12 months: **1,667/s**

Per evaluation: 3 reads (Q3, Q4, Q5) + 2 writes (Q6, Q8); per decision another 2 writes (Q7, Q9).

| Operation (12 months) | Calculation | Ops/s |
| --- | --- | --- |
| Sensor writes | 20,000 | 20,000 |
| Loop reads | 1,667 × 3 | 5,000 |
| Loop writes (every evaluation) | 1,667 × 2 | 3,333 |
| Decision writes | 1,667 × 5% × 2 | 167 |
| API reads (est.) | 20,000 daily users × 30 requests ÷ 86,400 × 5 peak factor | ~35 |
| **Total client ops** | | **~28,500/s** (burst ~68,500/s) |

Replica work (RF 3; reads at LOCAL_QUORUM touch 2 replicas, LOCAL_ONE touch 1):

- Writes: (20,000 + 3,333 + 167) × 3 ≈ **70,500 replica writes/s**
- Reads: ~5,035 × ~1.4 average ≈ **7,000 replica reads/s**
- Total ≈ **77,500 replica ops/s** sustained (planned as 78,000)

### 8.3 Cluster sizing

Planning rule: ~5,000 replica ops/s per vCPU at p99 < 5 ms, CPU kept below 60% (conservative; to be measured).

| | Launch | 12 months |
| --- | --- | --- |
| Replica ops/s | ~7,800 | ~78,000 |
| vCPUs needed (÷ 5,000 ÷ 0.6) | ~3 | ~26 |
| Proposed cluster | 3 nodes × 4 vCPU, 32 GB RAM | 3 nodes × 16 vCPU, 128 GB RAM (or 6 × 8) |

Minimum is 3 nodes for RF 3. ScyllaDB pins one shard per vCPU, so the shard-aware driver matters more as cores grow.

### 8.4 Storage

Sensor data per day = rows/s × 86,400 × 100 B

- Launch: 2,000 × 86,400 × 100 B = **17.3 GB/day**
- 12 months: 20,000 × 86,400 × 100 B = **172.8 GB/day**

| Dataset | Launch (90-day raw TTL) | 12 months (30-day raw TTL) |
| --- | --- | --- |
| Raw readings, 1 replica | 17.3 GB × 90 = 1.56 TB | 172.8 GB × 30 = 5.18 TB |
| Hourly rollups, 2 years, 1 replica | 0.21 TB | 2.1 TB |
| Decision log, 2 years, 1 replica | 167 × 5% × 86,400 × 500 B × 730 ≈ 0.26 TB | ≈ 2.6 TB |
| **Total, 1 replica** | ~2.0 TB | ~9.9 TB |
| × RF 3 | ~6.1 TB | ~29.6 TB |
| ÷ 2.5 compression | **~2.4 TB on disk** | **~11.9 TB on disk** |
| Per node (3 nodes) | ~0.8 TB | ~4 TB |
| Disk to provision per node (≤ 50% full) | ≥ 1.6 TB NVMe | ≥ 8 TB NVMe (or 6 nodes × 4 TB) |

**Finding:** keeping raw readings for 90 days at 100,000 fields would need ~15.6 TB per replica before compression. The plan is to cut raw retention to 30 days at scale and keep hourly rollups for 2 years. If every evaluation were logged instead of only decisions, the decision log would be 20× larger (~52 TB per replica over 2 years); §3.5 avoids this.

### 8.5 Partition sizes

| Table | Rows per partition | Size | Limit |
| --- | --- | --- | --- |
| sensor_readings (device, day) | 4 metrics × 1,440 min = 5,760 | ~0.6 MB | < 100 MB ✓ |
| sensor_hourly (device, month) | 4 × 24 × 31 = 2,976 | ~0.4 MB | ✓ |
| decision_log (field, month) | 1,440 × 31 × 5% ≈ 2,232 | ~1.1 MB | ✓ |
| feed_by_farmer (farmer) | ≤ ~500 (90-day TTL) | < 0.5 MB | ✓ |
| fields_by_cell (cell) | ~20–200 fields | small | ✓ |

### 8.6 Engine sizing

- Memory: 100,000 tasks × ~8 KB (task + cached state + channel) ≈ **0.8 GB** in total.
- CPU: 1,667 evaluations/s × ~2 ms CPU (features + ONNX inference) ≈ **3.3 cores**. Plan 4 workers × 4 vCPU for headroom and failover.
- In-flight DB requests (Little's law: L = λ × W): 28,500 ops/s × 0.003 s ≈ **86 concurrent requests** across the fleet. A per-worker semaphore of 256 permits is ample and caps damage during a slowdown.

### 8.7 Loop latency budget (UC-1)

| Step | p99 budget |
| --- | --- |
| Reading accepted by broker → wake delivered | 100 ms |
| Reads Q3 + Q4 + Q5 (concurrent) | 5 ms |
| Feature building + model | 25 ms |
| Safety guard | 1 ms |
| Writes Q6–Q9 (concurrent) | 3 ms |
| Notification enqueued | 20 ms |
| **Total** | **~155 ms** (target < 2 s; the rest is headroom for retries and queueing) |

### 8.8 Other

- Ingest bandwidth: 300,000 devices × ~150 B ÷ 60 s ≈ **0.75 MB/s**.
- Weather API calls: ~5,000 grid cells × 1/hour ≈ **1.4 calls/s**.
- Push notifications: at 5% decision rate, ~83/s at 12 months; severe-weather fan-out can reach 100,000 in < 60 s → notifier must sustain **≥ 1,700 sends/s** in bursts.

## 9. Reliability and consistency

| Concern | Approach |
| --- | --- |
| Node failure | RF 3 + LOCAL_QUORUM: reads and writes continue with one node down (NFR-07/08) |
| Engine worker failure | Heartbeat expires in 10 s; fields re-hashed to other workers; timer guarantees every field runs within 15 min |
| Duplicate readings | Primary key `(device_id, day), ts, metric` makes re-inserts overwrite identically |
| Duplicate valve commands | `cmd_id` idempotency on device; `expires_at` on every command |
| Counter retries | No automatic retry on counter timeouts; accept rare undercount |
| Back-pressure | Bounded channels; semaphore on DB permits; ingest sheds to the MQTT broker's queue when Scylla p99 > 20 ms |
| Clock skew | Server-side timestamps for decisions; device `ts` validated within ±10 min of receipt |
| Data repair | Scylla Manager weekly repair; backups daily to object storage, restore tested monthly |

## 10. Security

- TLS 1.3 for all external traffic; mTLS or per-device keys for MQTT; encrypted node-to-node and client-to-node traffic in ScyllaDB.
- JWT access tokens (15 min) + rotating refresh tokens; RBAC checked in an `axum` middleware for every route. A refresh token works once, so the app sends one refresh at a time: requests that get a 401 together wait for it and are then retried with the new access token.
- Tenant isolation: every query is scoped by IDs derived from the token, never from request bodies alone.
- Secrets in a secret manager (no secrets in config files or images).
- `cargo audit` and `cargo deny` in CI; container image scanning.
- Audit: agronomist overrides and admin actions logged with actor and reason.

## 11. Deployment and configuration

| Environment | Purpose | ScyllaDB |
| --- | --- | --- |
| local | Developer machine via docker compose | 1 node |
| staging | Integration and load tests | 3 nodes (same shape as prod, smaller) |
| production | Live | 3+ nodes, RF 3 |

- Services ship as containers; deployed with Helm on Kubernetes (or systemd on VMs if simpler for the team).
- Config via environment variables with typed parsing at startup; startup fails fast on missing config. Secrets are delivered by the secret manager as files (`*_FILE`). See [config-and-secrets.md](config-and-secrets.md).
- Schema changes via versioned `.cql` migrations applied by a migration job before rollout; only additive changes in a single release.
- Zero-downtime deploys: rolling updates for stateless services; engine workers drain their fields before stopping.

## 12. Testing

| Level | What | Tooling |
| --- | --- | --- |
| Unit | Feature builders, safety rules, scheduling hash | `cargo test`, `proptest` |
| Integration | Services against a real ScyllaDB container | `testcontainers` |
| Contract | REST and MQTT payloads | JSON schema tests, OpenAPI |
| Model | Offline accuracy, bias by crop/region, regression on a fixed test set | Python training pipeline |
| Load | p99 loop lag and DB latency vs loop count (50 → 1,000 → 10,000) | `farm-loadsim` + `valve-sim`, `make loadtest-sweep`, Grafana |
| Chaos | Kill a Scylla node, kill an engine worker, broker restart during load | Scripts + game days |

**Release gate:** load test at 2× current production loop count with DB p99 read < 5 ms / write < 3 ms and loop p99 < 2 s; p99 may not rise more than 20% versus the previous release.

**Simulated traffic.** `farm-loadsim` spreads each round of readings evenly over the interval (real sensors are not synchronised) and lets each sensor's moisture drift slowly, so decisions change about as often as in a field. With valves on, every field gets one and `valve-sim` answers each command with `done`. The engine and ingest export `db_query_seconds{op="read"|"write"}`, timed around every prepared statement, for the DB gates. After the readings, `feed-load` calls `GET /v1/feed` for the simulated farmers (each simulated field is its own farmer) and the run fails if p95 is over 300 ms (NFR-03).

## 13. Monitoring and SLOs

| SLO | Indicator | Objective |
| --- | --- | --- |
| Decision freshness | Reading → decision written, p99 | < 2 s, 99.5% of 5-min windows |
| DB latency | Scylla read / write p99 per shard | < 5 ms / < 3 ms |
| API latency | p95 per route (`http_request_duration_seconds{route}`) | < 300 ms |
| Availability | Successful API requests | 99.9% monthly |
| Alert delivery | Severe weather alerts handed to the notifier after the forecast is stored (`weather_alert_seconds`) | 100% within 60 s |

Dashboards: Scylla Monitoring Stack (per-shard latency, compactions, hot partitions, cache hit rate), engine (loops owned per worker, iteration latency histogram, wake backlog, semaphore wait time, model latency, guard blocks), ingest (msgs/s, de-dup rate, write latency), API (RED metrics per route), notifier (sends/s, failures by channel).

## 14. Open technical decisions

- [ ] NATS JetStream vs Redpanda/Kafka for wake events (NATS assumed for simplicity)
- [ ] Self-hosted ScyllaDB vs ScyllaDB Cloud
- [x] Mobile framework: **React Native (Expo) + HeroUI Native** (decided 2026-12-02)
- [ ] Image model hosting: CPU-only vs a small GPU pool
- [ ] LLM provider and data-residency requirements
- [x] Weather provider: **Open-Meteo** (decided 2026-12-03). Free API for development; the paid API with a key in production, since the free terms are non-commercial only
- [ ] Reading interval per sensor type (60 s assumed; 5 min would cut sensor storage and write load by 5×)
