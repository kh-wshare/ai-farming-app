//! Farms, fields and devices (FR-02, FR-03).
//!
//! A farm belongs to the account that created it (`farms_by_owner`); its fields carry that owner
//! as `field_state.farmer_id`. Every route here is for farmers and managers, and only on their
//! own farms: someone else's farm, field or device answers 404, like a missing one.

pub mod geo;
pub mod routes;
pub mod store;

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use farm_common::model::FieldState;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use geo::Point;

/// Default confidence that automatic watering needs (FR-11), as in the engine.
pub const DEFAULT_AUTO_THRESHOLD: f32 = 0.85;
pub const DEFAULT_STAGE: &str = "seedling";

#[derive(Debug, Clone, Serialize)]
pub struct Farm {
    pub farm_id: Uuid,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct NewFarm {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct NewField {
    pub name: String,
    pub crop: String,
    #[serde(default)]
    pub variety: Option<String>,
    #[serde(default)]
    pub planting_date: Option<NaiveDate>,
    #[serde(default)]
    pub soil_type: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    pub boundary: Vec<Point>,
    /// Measured area; computed from the boundary when left out.
    #[serde(default)]
    pub area_ha: Option<f32>,
}

/// `PATCH /v1/fields/{id}`: only the fields present change.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldPatch {
    pub name: Option<String>,
    pub crop: Option<String>,
    pub variety: Option<String>,
    pub planting_date: Option<NaiveDate>,
    pub soil_type: Option<String>,
    pub stage: Option<String>,
    /// Target soil moisture band, percent: `moisture_low`, `moisture_high`.
    pub thresholds: Option<HashMap<String, f32>>,
    pub automation_enabled: Option<bool>,
    pub auto_threshold: Option<f32>,
    pub max_litres_day: Option<f32>,
}

/// What `fields_by_farm` holds about a field.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldDetails {
    pub field_id: Uuid,
    pub farm_id: Uuid,
    pub name: String,
    pub crop: String,
    pub variety: Option<String>,
    pub planting_date: Option<NaiveDate>,
    pub soil_type: Option<String>,
    pub area_ha: f32,
    pub boundary: Vec<Point>,
}

/// The decision loop's settings for a field, in `field_state`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldSettings {
    pub crop: String,
    pub stage: String,
    pub thresholds: HashMap<String, f32>,
    pub automation_enabled: bool,
    pub auto_threshold: f32,
    pub max_litres_day: f32,
}

impl From<&FieldState> for FieldSettings {
    fn from(s: &FieldState) -> Self {
        Self {
            crop: s.crop.clone(),
            stage: s.stage.clone(),
            thresholds: s.thresholds.clone(),
            automation_enabled: s.automation_enabled,
            auto_threshold: s.auto_threshold,
            max_litres_day: s.max_litres_day,
        }
    }
}

/// A field as the app shows it: details, settings and the latest reading.
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    #[serde(flatten)]
    pub details: FieldDetails,
    pub stage: String,
    pub grid_cell: String,
    pub soil_moisture: Option<f32>,
    pub last_reading_at: Option<DateTime<Utc>>,
    pub thresholds: HashMap<String, f32>,
    pub automation_enabled: bool,
    pub auto_threshold: f32,
    pub max_litres_day: f32,
}

impl Field {
    pub fn new(details: FieldDetails, state: Option<&FieldState>) -> Self {
        Self {
            details,
            stage: state.map(|s| s.stage.clone()).unwrap_or_default(),
            grid_cell: state.map(|s| s.grid_cell.clone()).unwrap_or_default(),
            soil_moisture: state.and_then(|s| s.soil_moisture),
            last_reading_at: state.and_then(|s| s.last_reading_at),
            thresholds: state.map(|s| s.thresholds.clone()).unwrap_or_default(),
            automation_enabled: state.is_some_and(|s| s.automation_enabled),
            auto_threshold: state.map_or(DEFAULT_AUTO_THRESHOLD, |s| s.auto_threshold),
            max_litres_day: state.map_or(0.0, |s| s.max_litres_day),
        }
    }
}

/// A display name: trimmed, 1–80 characters.
pub fn clean_name(raw: &str, what: &str) -> Result<String, String> {
    let name = raw.trim();
    match name.chars().count() {
        0 => Err(format!("{what} is empty")),
        1..=80 => Ok(name.to_owned()),
        _ => Err(format!("{what} is longer than 80 characters")),
    }
}

/// A short lower-case label such as a crop, variety, soil type or stage: `[a-z][a-z0-9 _-]*`,
/// at most 40 characters.
pub fn clean_label(raw: &str, what: &str) -> Result<String, String> {
    let label = raw.trim().to_lowercase();
    let ok = (1..=40).contains(&label.len())
        && label.starts_with(|c: char| c.is_ascii_lowercase())
        && label
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ' ' | '_' | '-'));
    if ok {
        Ok(label)
    } else {
        Err(format!(
            "{what} must be 1–40 letters, digits, spaces, _ or -, starting with a letter"
        ))
    }
}

fn clean_thresholds(t: &HashMap<String, f32>) -> Result<HashMap<String, f32>, String> {
    for (k, v) in t {
        if !matches!(k.as_str(), "moisture_low" | "moisture_high") {
            return Err(format!(
                "unknown threshold {k:?}: use moisture_low and moisture_high"
            ));
        }
        if !v.is_finite() || !(0.0..=100.0).contains(v) {
            return Err(format!("{k} must be a percentage, 0–100"));
        }
    }
    if let (Some(lo), Some(hi)) = (t.get("moisture_low"), t.get("moisture_high"))
        && lo >= hi
    {
        return Err("moisture_low must be below moisture_high".into());
    }
    Ok(t.clone())
}

/// Applies `patch`, checking each value and the result as a whole.
pub fn apply_patch(
    details: &mut FieldDetails,
    settings: &mut FieldSettings,
    patch: FieldPatch,
) -> Result<(), String> {
    if let Some(v) = patch.name {
        details.name = clean_name(&v, "name")?;
    }
    if let Some(v) = patch.crop {
        details.crop = clean_label(&v, "crop")?;
        settings.crop = details.crop.clone();
    }
    if let Some(v) = patch.variety {
        details.variety = Some(clean_label(&v, "variety")?);
    }
    if let Some(v) = patch.planting_date {
        details.planting_date = Some(v);
    }
    if let Some(v) = patch.soil_type {
        details.soil_type = Some(clean_label(&v, "soil_type")?);
    }
    if let Some(v) = patch.stage {
        settings.stage = clean_label(&v, "stage")?;
    }
    if let Some(t) = patch.thresholds {
        let mut merged = settings.thresholds.clone();
        merged.extend(clean_thresholds(&t)?);
        settings.thresholds = clean_thresholds(&merged)?;
    }
    if let Some(v) = patch.auto_threshold {
        if !(0.5..=1.0).contains(&v) {
            return Err("auto_threshold must be between 0.5 and 1".into());
        }
        settings.auto_threshold = v;
    }
    if let Some(v) = patch.max_litres_day {
        if !v.is_finite() || !(0.0..=1_000_000.0).contains(&v) {
            return Err("max_litres_day must be between 0 and 1,000,000".into());
        }
        settings.max_litres_day = v;
    }
    if let Some(v) = patch.automation_enabled {
        settings.automation_enabled = v;
    }
    // The safety guard reads max_litres_day = 0 as "no limit" (NFR-13): automatic watering
    // always needs a daily limit.
    if settings.automation_enabled && settings.max_litres_day <= 0.0 {
        return Err("set max_litres_day above 0 before turning on automation".into());
    }
    Ok(())
}

/// Device kinds that can be paired (tech spec §4.1 `devices.kind`).
pub fn clean_device_kind(raw: &str) -> Result<&'static str, String> {
    match raw.trim() {
        "soil" => Ok("soil"),
        "weather" => Ok("weather"),
        "valve" => Ok("valve"),
        _ => Err("kind must be soil, weather or valve".into()),
    }
}

/// The id for a new farm or field. With an `Idempotency-Key`, a retried POST gets the same id
/// and so rewrites the same rows instead of creating a duplicate.
pub fn new_id(owner: Uuid, what: &str, idempotency_key: Option<&str>) -> Uuid {
    match idempotency_key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(key) => Uuid::new_v5(&owner, format!("{what}:{key}").as_bytes()),
        None => Uuid::new_v4(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> (FieldDetails, FieldSettings) {
        (
            FieldDetails {
                field_id: Uuid::nil(),
                farm_id: Uuid::nil(),
                name: "North paddy".into(),
                crop: "rice".into(),
                variety: None,
                planting_date: None,
                soil_type: None,
                area_ha: 2.1,
                boundary: vec![],
            },
            FieldSettings {
                crop: "rice".into(),
                stage: "tillering".into(),
                thresholds: HashMap::from([("moisture_low".into(), 25.0)]),
                automation_enabled: false,
                auto_threshold: DEFAULT_AUTO_THRESHOLD,
                max_litres_day: 0.0,
            },
        )
    }

    #[test]
    fn labels_and_names_are_cleaned() {
        assert_eq!(
            clean_label(" Jasmine Rice ", "variety").as_deref(),
            Ok("jasmine rice")
        );
        assert!(clean_label("", "crop").is_err());
        assert!(clean_label("1rice", "crop").is_err());
        assert!(clean_label("rice;drop", "crop").is_err());
        assert!(clean_label(&"a".repeat(41), "crop").is_err());
        assert_eq!(
            clean_name("  River plot ", "name").as_deref(),
            Ok("River plot")
        );
        assert!(clean_name("   ", "name").is_err());
        assert!(
            clean_name(&"é".repeat(80), "name").is_ok(),
            "counts characters"
        );
    }

    #[test]
    fn patch_changes_only_what_it_names() {
        let (mut d, mut s) = field();
        let (d0, s0) = (d.clone(), s.clone());
        apply_patch(
            &mut d,
            &mut s,
            FieldPatch {
                stage: Some("Heading".into()),
                thresholds: Some(HashMap::from([("moisture_high".into(), 35.0)])),
                ..FieldPatch::default()
            },
        )
        .expect("valid");
        assert_eq!(d, d0);
        assert_eq!(s.stage, "heading");
        assert_eq!(s.thresholds.get("moisture_low"), Some(&25.0), "kept");
        assert_eq!(s.thresholds.get("moisture_high"), Some(&35.0));
        assert_eq!(s.crop, s0.crop);

        apply_patch(
            &mut d,
            &mut s,
            FieldPatch {
                crop: Some("maize".into()),
                ..FieldPatch::default()
            },
        )
        .expect("valid");
        assert_eq!((d.crop.as_str(), s.crop.as_str()), ("maize", "maize"));
    }

    #[test]
    fn automation_needs_a_daily_limit() {
        let (mut d, mut s) = field();
        let on = || FieldPatch {
            automation_enabled: Some(true),
            ..FieldPatch::default()
        };
        let err = apply_patch(&mut d, &mut s, on()).expect_err("no limit");
        assert!(err.contains("max_litres_day"), "{err}");

        let (mut d, mut s) = field();
        apply_patch(
            &mut d,
            &mut s,
            FieldPatch {
                max_litres_day: Some(4000.0),
                ..on()
            },
        )
        .expect("limit set");
        assert!(s.automation_enabled);

        let err = apply_patch(
            &mut d,
            &mut s,
            FieldPatch {
                max_litres_day: Some(0.0),
                ..FieldPatch::default()
            },
        )
        .expect_err("limit removed while on");
        assert!(err.contains("max_litres_day"), "{err}");
    }

    #[test]
    fn patch_rejects_bad_values() {
        let cases = [
            FieldPatch {
                thresholds: Some(HashMap::from([("moisture_high".into(), 20.0)])),
                ..FieldPatch::default()
            },
            FieldPatch {
                thresholds: Some(HashMap::from([("ph".into(), 6.5)])),
                ..FieldPatch::default()
            },
            FieldPatch {
                thresholds: Some(HashMap::from([("moisture_low".into(), 120.0)])),
                ..FieldPatch::default()
            },
            FieldPatch {
                auto_threshold: Some(0.2),
                ..FieldPatch::default()
            },
            FieldPatch {
                max_litres_day: Some(-1.0),
                ..FieldPatch::default()
            },
            FieldPatch {
                name: Some(" ".into()),
                ..FieldPatch::default()
            },
        ];
        for patch in cases {
            let (mut d, mut s) = field();
            let shown = format!("{patch:?}");
            assert!(apply_patch(&mut d, &mut s, patch).is_err(), "{shown}");
        }
    }

    #[test]
    fn ids_repeat_for_a_retried_post_only() {
        let owner = Uuid::new_v4();
        let a = new_id(owner, "farm", Some("k1"));
        assert_eq!(a, new_id(owner, "farm", Some("k1")));
        assert_ne!(a, new_id(owner, "field", Some("k1")), "per kind");
        assert_ne!(a, new_id(Uuid::new_v4(), "farm", Some("k1")), "per owner");
        assert_ne!(new_id(owner, "farm", None), new_id(owner, "farm", None));
        assert_ne!(new_id(owner, "farm", Some(" ")), a);
    }

    #[test]
    fn device_kinds() {
        assert_eq!(clean_device_kind("valve"), Ok("valve"));
        assert!(clean_device_kind("camera").is_err());
    }
}
