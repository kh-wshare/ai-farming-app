//! Crop calendars and soil-moisture targets for the irrigation rules (UC-1).
//!
//! Each crop has stages by days after planting, and per stage a target band of volumetric soil
//! moisture (percent, for a loam) and the depth of the root zone the water has to fill. Soil type
//! moves the band: sand holds less water at the same tension, clay more.
//!
//! These are agronomic planning defaults for the pilot crops (FAO-56 root depths, stage
//! sensitivity). An agronomist can override a field's band with its `moisture_low` /
//! `moisture_high` thresholds, which always win.

use std::collections::HashMap;

use chrono::NaiveDate;

/// One crop stage: from `from_day` days after planting until the next stage starts.
#[derive(Debug, Clone, Copy)]
struct Stage {
    name: &'static str,
    from_day: i64,
    /// Target band for a loam, percent.
    low: f32,
    high: f32,
    /// Root-zone depth to refill, mm.
    root_mm: f32,
}

const fn stage(name: &'static str, from_day: i64, low: f32, high: f32, root_mm: f32) -> Stage {
    Stage {
        name,
        from_day,
        low,
        high,
        root_mm,
    }
}

/// A crop's calendar, and the stage used when neither the planting date nor the stored stage
/// says where the field is.
struct Calendar {
    stages: &'static [Stage],
    fallback: usize,
}

// Rice (~120 days): wettest at flowering, drained before harvest.
const RICE: Calendar = Calendar {
    stages: &[
        stage("seedling", 0, 30.0, 40.0, 100.0),
        stage("tillering", 21, 25.0, 35.0, 200.0),
        stage("panicle", 56, 30.0, 40.0, 250.0),
        stage("flowering", 76, 32.0, 42.0, 300.0),
        stage("ripening", 91, 20.0, 30.0, 300.0),
    ],
    fallback: 1,
};

// Maize (~110 days): most sensitive at tasselling and silking.
const MAIZE: Calendar = Calendar {
    stages: &[
        stage("seedling", 0, 20.0, 30.0, 150.0),
        stage("vegetative", 21, 22.0, 32.0, 400.0),
        stage("flowering", 51, 26.0, 36.0, 600.0),
        stage("grain filling", 76, 22.0, 32.0, 600.0),
        stage("maturity", 101, 16.0, 26.0, 600.0),
    ],
    fallback: 1,
};

// Chili (~150 days): flowers drop when it dries out.
const CHILI: Calendar = Calendar {
    stages: &[
        stage("seedling", 0, 24.0, 34.0, 150.0),
        stage("vegetative", 26, 22.0, 32.0, 300.0),
        stage("flowering", 61, 24.0, 34.0, 400.0),
        stage("fruiting", 91, 22.0, 32.0, 400.0),
    ],
    fallback: 1,
};

// Leafy and other short vegetables (~70 days): shallow roots, kept evenly moist.
const VEGETABLES: Calendar = Calendar {
    stages: &[
        stage("seedling", 0, 26.0, 36.0, 100.0),
        stage("vegetative", 16, 24.0, 34.0, 200.0),
        stage("harvest", 41, 24.0, 34.0, 250.0),
    ],
    fallback: 1,
};

// Cassava (~300 days): drought tolerant once established.
const CASSAVA: Calendar = Calendar {
    stages: &[
        stage("establishment", 0, 20.0, 30.0, 200.0),
        stage("vegetative", 61, 15.0, 25.0, 500.0),
        stage("root bulking", 181, 15.0, 25.0, 600.0),
    ],
    fallback: 1,
};

// Any other crop: a middle band and a 30 cm root zone.
const OTHER: Calendar = Calendar {
    stages: &[stage("growing", 0, 25.0, 35.0, 300.0)],
    fallback: 0,
};

fn calendar(crop: &str) -> &'static Calendar {
    let crop = crop.to_ascii_lowercase();
    if crop.contains("rice") || crop.contains("paddy") {
        &RICE
    } else if crop.contains("maize") || crop.contains("corn") {
        &MAIZE
    } else if crop.contains("chili") || crop.contains("chilli") || crop.contains("pepper") {
        &CHILI
    } else if crop.contains("cassava") {
        &CASSAVA
    } else if crop.contains("vegetable") {
        &VEGETABLES
    } else {
        &OTHER
    }
}

/// Stored stage labels that mean one of the calendar's stages.
const ALIASES: &[(&str, &str)] = &[
    ("heading", "flowering"),
    ("anthesis", "flowering"),
    ("booting", "panicle"),
    ("grain", "ripening"),
    ("milk", "ripening"),
    ("dough", "ripening"),
    ("tassel", "flowering"),
    ("silk", "flowering"),
    ("fruit", "fruiting"),
    ("nursery", "seedling"),
    ("emergence", "seedling"),
];

/// Multiplier on the loam band for a soil type label.
fn soil_factor(soil: Option<&str>) -> f32 {
    let Some(soil) = soil.map(str::to_ascii_lowercase) else {
        return 1.0;
    };
    if soil.contains("clay") {
        if soil.contains("loam") { 1.1 } else { 1.2 }
    } else if soil.starts_with("sandy") {
        0.85
    } else if soil.contains("sand") {
        0.7
    } else if soil.contains("silt") {
        1.05
    } else {
        1.0
    }
}

/// What the irrigation rules aim for on a field today.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// The calendar stage used.
    pub stage: &'static str,
    /// Water below this, percent.
    pub low: f32,
    /// Refill up to this, percent.
    pub high: f32,
    /// Root-zone depth, mm.
    pub root_mm: f32,
}

/// The field's facts the target depends on.
pub struct FieldFacts<'a> {
    pub crop: &'a str,
    /// The stage stored on the field; used when there is no planting date.
    pub stage: &'a str,
    pub planting_date: Option<NaiveDate>,
    pub soil_type: Option<&'a str>,
    /// Agronomist overrides: `moisture_low`, `moisture_high`.
    pub thresholds: &'a HashMap<String, f32>,
}

/// The stage, band and root depth for a field on `today`. The stage comes from the planting date
/// when there is one (no one updates a stored stage through a season), else from the stored
/// label, else the crop's main growing stage.
pub fn target(field: &FieldFacts<'_>, today: NaiveDate) -> Target {
    let cal = calendar(field.crop);
    let by_date = field
        .planting_date
        .map(|p| (today - p).num_days())
        .filter(|d| *d >= 0)
        .and_then(|days| cal.stages.iter().rev().find(|s| days >= s.from_day));
    let by_label = || {
        let label = field.stage.to_ascii_lowercase().replace(['_', '-'], " ");
        let name = ALIASES
            .iter()
            .find(|(alias, _)| label.contains(alias))
            .map_or(label.as_str(), |(_, name)| name);
        cal.stages.iter().find(|s| name.contains(s.name))
    };
    let s = by_date
        .or_else(by_label)
        .unwrap_or(&cal.stages[cal.fallback]);

    let factor = soil_factor(field.soil_type);
    // To 0.1 point: the band is shown to farmers and stored with the decision.
    let soil = |v: f32| (v * factor * 10.0).round() / 10.0;
    let low = field
        .thresholds
        .get("moisture_low")
        .copied()
        .unwrap_or_else(|| soil(s.low));
    let high = field
        .thresholds
        .get("moisture_high")
        .copied()
        .unwrap_or_else(|| soil(s.high))
        .max(low);
    Target {
        stage: s.name,
        low,
        high,
        root_mm: s.root_mm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts<'a>(
        crop: &'a str,
        stage: &'a str,
        planted: Option<NaiveDate>,
        soil: Option<&'a str>,
        thresholds: &'a HashMap<String, f32>,
    ) -> FieldFacts<'a> {
        FieldFacts {
            crop,
            stage,
            planting_date: planted,
            soil_type: soil,
            thresholds,
        }
    }

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).expect("date") + chrono::Days::new(d.into())
    }

    #[test]
    fn the_planting_date_sets_the_stage() {
        let none = HashMap::new();
        let planted = Some(day(0));
        let at = |days| target(&facts("rice", "seedling", planted, None, &none), day(days));
        assert_eq!(at(5).stage, "seedling");
        assert_eq!(at(30).stage, "tillering");
        assert_eq!(
            (at(30).low, at(30).high, at(30).root_mm),
            (25.0, 35.0, 200.0)
        );
        assert_eq!(at(80).stage, "flowering");
        assert_eq!(at(200).stage, "ripening");
    }

    #[test]
    fn without_a_date_the_stored_stage_or_the_crop_default() {
        let none = HashMap::new();
        let today = day(0);
        let t = |crop, stage| target(&facts(crop, stage, None, None, &none), today).stage;
        assert_eq!(t("rice", "Heading"), "flowering");
        assert_eq!(t("rice", "early_tillering"), "tillering");
        assert_eq!(t("maize", "tasselling"), "flowering");
        assert_eq!(t("rice", "unknown"), "tillering");
        assert_eq!(t("dragon fruit", "anything"), "growing");
        // A planting date in the future says nothing yet.
        let later = Some(day(10));
        assert_eq!(
            target(&facts("rice", "tillering", later, None, &none), today).stage,
            "tillering"
        );
    }

    #[test]
    fn soil_moves_the_band_and_thresholds_override_it() {
        let none = HashMap::new();
        let today = day(0);
        let band = |soil| {
            let t = target(&facts("rice", "tillering", None, soil, &none), today);
            (t.low, t.high)
        };
        assert_eq!(band(None), (25.0, 35.0));
        assert_eq!(band(Some("sand")), (17.5, 24.5));
        assert_eq!(band(Some("sandy loam")), (21.3, 29.8));
        assert_eq!(band(Some("clay")), (30.0, 42.0));

        let set = HashMap::from([("moisture_low".to_owned(), 28.0)]);
        let t = target(&facts("rice", "tillering", None, Some("clay"), &set), today);
        assert_eq!(
            (t.low, t.high),
            (28.0, 42.0),
            "low from the field, high from the table"
        );
    }
}
