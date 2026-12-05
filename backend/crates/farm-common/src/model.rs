//! Domain types shared across services.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The loop's working memory: one row in `farm.field_state`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldState {
    pub field_id: Uuid,
    pub farm_id: Option<Uuid>,
    pub farmer_id: Option<Uuid>,
    pub crop: String,
    pub stage: String,
    pub grid_cell: String,
    pub soil_moisture: Option<f32>,
    pub last_reading_at: Option<DateTime<Utc>>,
    pub last_decision: Option<String>,
    /// Id of `last_decision` in `decision_log`.
    #[serde(default)]
    pub last_decision_id: Option<Uuid>,
    /// Advice the farmer rejected or snoozed, held back for a while (FR-10).
    #[serde(default)]
    pub hold: Option<Hold>,
    pub automation_enabled: bool,
    pub auto_threshold: f32,
    pub max_litres_day: f32,
    pub thresholds: HashMap<String, f32>,
    /// Severe weather the farmer was told about: kind → when that event ends (UC-4).
    #[serde(default)]
    pub weather_alerts: HashMap<String, DateTime<Utc>>,
    /// Pests the farmer was warned about: pest in lower case → when (#30).
    #[serde(default)]
    pub outbreak_alerts: HashMap<String, DateTime<Utc>>,
}

impl FieldState {
    /// Lower bound of the target soil-moisture band for the current crop stage (percent).
    pub fn moisture_target_low(&self) -> f32 {
        self.thresholds.get("moisture_low").copied().unwrap_or(25.0)
    }
}

/// Advice of one kind that the loop does not give again until `until` (FR-10). Set by farm-api
/// when the farmer rejects or snoozes the field's latest decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hold {
    /// Decision kind held back, e.g. `irrigate`.
    pub kind: String,
    pub until: DateTime<Utc>,
    /// Snoozed: give the advice again when the hold ends, if the model still proposes it.
    /// Rejected: it comes back only when the advice changes.
    pub repeat: bool,
}

/// A device reading as published over MQTT (`farm/{farm_id}/device/{device_id}/reading`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadingPayload {
    /// Unix seconds, set by the device.
    pub ts: i64,
    /// Metric name → value, e.g. `{"soil_moisture": 18.2}`.
    pub m: HashMap<String, f32>,
    /// Battery voltage.
    #[serde(default)]
    pub bat: Option<f32>,
    /// Monotonic sequence number for gap detection.
    #[serde(default)]
    pub seq: Option<u64>,
}

/// A wake event sent from ingest to the decision engine over NATS (`wake.<shard>`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeEvent {
    pub field_id: Uuid,
    pub reason: WakeReason,
    pub ts: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeReason {
    Data,
    Weather,
    Timer,
    Feedback,
    /// An outbreak was reported in the field's region (#30).
    Outbreak,
}

/// Hourly forecast for one grid cell.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForecastHour {
    pub hour: DateTime<Utc>,
    pub rain_mm: f32,
    pub temp_c: f32,
    /// Relative humidity, percent.
    pub humidity: f32,
    pub wind_kmh: f32,
    /// WMO weather code (Open-Meteo's `weather_code`). `None` on forecasts pulled before V010.
    #[serde(default)]
    pub weather_code: Option<i16>,
}

/// What a model proposes before the safety guard checks it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Proposal {
    Irrigate {
        litres: f32,
        confidence: f32,
        reason: String,
    },
    Wait {
        confidence: f32,
        reason: String,
    },
}

impl Proposal {
    pub fn confidence(&self) -> f32 {
        match self {
            Proposal::Irrigate { confidence, .. } | Proposal::Wait { confidence, .. } => {
                *confidence
            }
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Proposal::Irrigate { .. } => "irrigate",
            Proposal::Wait { .. } => "wait",
        }
    }
}

/// Number of NATS wake shards. Keep in sync between ingest and engine.
/// The safety guard's results (farm-engine `safety.rs`, tech spec §3.6), stored in
/// `decision_log.guard_result`.
pub mod guard {
    /// Every check passed and automation is on: the decision became a valve command.
    pub const AUTOMATE: &str = "automate";
    /// A wait proposal: there is nothing to check.
    pub const NOT_AN_ACTION: &str = "not_an_action";
    pub const DAILY_WATER_CAP: &str = "daily_water_cap";
    pub const RAIN_FORECAST: &str = "rain_forecast";
    pub const STALE_DATA: &str = "stale_data";
    pub const AUTOMATION_OFF: &str = "automation_off";
    pub const LOW_CONFIDENCE: &str = "low_confidence";

    /// The checks in the order the guard runs them. It stops at the first that fails and stores
    /// that one's name, so the ones before it passed.
    pub const CHECKS: [&str; 5] = [
        DAILY_WATER_CAP,
        RAIN_FORECAST,
        STALE_DATA,
        AUTOMATION_OFF,
        LOW_CONFIDENCE,
    ];

    /// The checks a decision passed, from its stored guard result.
    pub fn passed(result: &str) -> &'static [&'static str] {
        if result == AUTOMATE {
            return &CHECKS;
        }
        match CHECKS.iter().position(|c| *c == result) {
            Some(i) => &CHECKS[..i],
            None => &[],
        }
    }
}

pub const WAKE_SHARDS: u32 = 1024;

/// Shard a field's wake events go to.
/// The id under which a field's hand-measured readings are stored in `sensor_readings` (FR-03):
/// fixed per field, so they can be read back like a sensor's.
pub fn manual_device_id(field_id: Uuid) -> Uuid {
    Uuid::new_v5(&field_id, b"manual-readings")
}

pub fn wake_shard(field_id: Uuid) -> u32 {
    // FNV-1a over the UUID bytes: stable across processes and Rust versions.
    let mut hash: u32 = 0x811c_9dc5;
    for b in field_id.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash % WAKE_SHARDS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_checks_before_the_failing_one_passed() {
        assert_eq!(guard::passed(guard::AUTOMATE), guard::CHECKS);
        assert_eq!(guard::passed(guard::DAILY_WATER_CAP), [] as [&str; 0]);
        assert_eq!(
            guard::passed(guard::STALE_DATA),
            [guard::DAILY_WATER_CAP, guard::RAIN_FORECAST]
        );
        assert!(guard::passed(guard::NOT_AN_ACTION).is_empty());
        assert!(guard::passed("something_new").is_empty());
    }

    #[test]
    fn reading_payload_parses_device_json() {
        let json = r#"{"ts":1764633600,"m":{"soil_moisture":18.2,"soil_temp":27.1},"bat":3.71,"seq":1042}"#;
        let p: ReadingPayload = serde_json::from_str(json).expect("valid payload");
        assert_eq!(p.ts, 1_764_633_600);
        assert_eq!(p.m.get("soil_moisture"), Some(&18.2));
        assert_eq!(p.seq, Some(1042));
    }

    #[test]
    fn wake_shard_is_stable_and_in_range() {
        let id = Uuid::parse_str("6f9619ff-8b86-d011-b42d-00cf4fc964ff").expect("uuid");
        let a = wake_shard(id);
        assert_eq!(a, wake_shard(id));
        assert!(a < WAKE_SHARDS);
    }
}
