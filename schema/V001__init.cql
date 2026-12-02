-- V001: initial schema. Source of truth: docs/technical-spec.md §4.
-- Rules: every query names a full partition key; no ALLOW FILTERING or secondary indexes on hot paths;
-- time series are bucketed (day / month / week) so no partition grows without bound.

-- ── Hot path ────────────────────────────────────────────────────────────────

-- Loop working memory: single-row partition, read and written every iteration.
CREATE TABLE IF NOT EXISTS farm.field_state (
  field_id           uuid PRIMARY KEY,
  farm_id            uuid,
  farmer_id          uuid,
  crop               text,
  stage              text,
  grid_cell          text,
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
  model_version      text
);

-- Raw sensor readings, one partition per device per day (~0.6 MB).
-- 2-day compaction windows: 90 days of TTL is 45 windows. ScyllaDB refuses more than
-- twcs_max_window_count (50), so 1-day windows only fit a TTL of 50 days or less.
CREATE TABLE IF NOT EXISTS farm.sensor_readings (
  device_id uuid,
  day       date,
  ts        timestamp,
  metric    text,
  value     float,
  PRIMARY KEY ((device_id, day), ts, metric)
) WITH CLUSTERING ORDER BY (ts DESC, metric ASC)
  AND default_time_to_live = 7776000
  AND compaction = {'class': 'TimeWindowCompactionStrategy',
                    'compaction_window_unit': 'DAYS', 'compaction_window_size': 2}
  AND gc_grace_seconds = 86400;

-- Hourly rollups kept for 2 years (model training, history screens).
CREATE TABLE IF NOT EXISTS farm.sensor_hourly (
  device_id uuid,
  month     text,
  hour      timestamp,
  metric    text,
  min_v     float,
  max_v     float,
  avg_v     float,
  n         int,
  PRIMARY KEY ((device_id, month), hour, metric)
) WITH CLUSTERING ORDER BY (hour DESC, metric ASC)
  AND default_time_to_live = 63072000;

CREATE TABLE IF NOT EXISTS farm.devices_by_field (
  field_id  uuid,
  device_id uuid,
  kind      text,
  PRIMARY KEY (field_id, device_id)
);

-- Append-only decision audit log (NFR-12). Only changes are logged; plain evaluations are counted.
CREATE TABLE IF NOT EXISTS farm.decision_log (
  field_id      uuid,
  month         text,
  decision_id   timeuuid,
  kind          text,
  inputs        text,
  output        text,
  confidence    float,
  model_version text,
  guard_result  text,
  feedback      text,
  PRIMARY KEY ((field_id, month), decision_id)
) WITH CLUSTERING ORDER BY (decision_id DESC)
  AND default_time_to_live = 63072000;

-- Counters: increment without read-before-write. Not idempotent: never auto-retried.
CREATE TABLE IF NOT EXISTS farm.field_counters (
  field_id      uuid,
  day           date,
  evaluations   counter,
  decisions     counter,
  water_litres  counter,
  alerts_sent   counter,
  actions_taken counter,
  PRIMARY KEY ((field_id, day))
);

-- App feed, denormalized: one partition per farmer.
CREATE TABLE IF NOT EXISTS farm.feed_by_farmer (
  farmer_id   uuid,
  created_at  timeuuid,
  field_id    uuid,
  decision_id timeuuid,
  title       text,
  reason      text,
  confidence  float,
  status      text,
  PRIMARY KEY (farmer_id, created_at)
) WITH CLUSTERING ORDER BY (created_at DESC)
  AND default_time_to_live = 7776000;

CREATE TABLE IF NOT EXISTS farm.weather_by_cell (
  grid_cell   text,
  forecast_at timestamp,
  hour        timestamp,
  rain_mm     float,
  temp_c      float,
  humidity    float,
  wind_kmh    float,
  PRIMARY KEY ((grid_cell), forecast_at, hour)
) WITH CLUSTERING ORDER BY (forecast_at DESC, hour ASC)
  AND default_time_to_live = 604800;

-- Cross-loop shared memory: outbreaks reported in a region this week.
CREATE TABLE IF NOT EXISTS farm.outbreaks_by_region (
  region_id   text,
  week        text,
  reported_at timeuuid,
  field_id    uuid,
  pest        text,
  confidence  float,
  PRIMARY KEY ((region_id, week), reported_at)
) WITH CLUSTERING ORDER BY (reported_at DESC)
  AND default_time_to_live = 7776000;

-- ── Reference data (low traffic) ────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS farm.users (
  user_id uuid PRIMARY KEY, phone text, name text, role text, lang text, created_at timestamp
);
CREATE TABLE IF NOT EXISTS farm.users_by_phone (phone text PRIMARY KEY, user_id uuid);
CREATE TABLE IF NOT EXISTS farm.farms_by_owner (
  owner_id uuid, farm_id uuid, name text, PRIMARY KEY (owner_id, farm_id)
);
CREATE TABLE IF NOT EXISTS farm.fields_by_farm (
  farm_id uuid, field_id uuid, name text, crop text, area_ha float, boundary text,
  PRIMARY KEY (farm_id, field_id)
);
CREATE TABLE IF NOT EXISTS farm.devices (
  device_id uuid PRIMARY KEY, field_id uuid, kind text, key_hash text, created_at timestamp
);
CREATE TABLE IF NOT EXISTS farm.device_status (
  device_id uuid PRIMARY KEY, last_seen timestamp, battery float, firmware text
);
CREATE TABLE IF NOT EXISTS farm.fields_by_cell (
  grid_cell text, field_id uuid, PRIMARY KEY (grid_cell, field_id)
);
CREATE TABLE IF NOT EXISTS farm.advised_farms (
  agronomist_id uuid, farm_id uuid, PRIMARY KEY (agronomist_id, farm_id)
);

-- Applied migrations, written by scripts/migrate.sh.
CREATE TABLE IF NOT EXISTS farm.schema_migrations (
  version text PRIMARY KEY, applied_at timestamp
);
