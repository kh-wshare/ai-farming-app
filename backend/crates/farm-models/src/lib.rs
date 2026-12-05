//! Decision models.
//!
//! Every model implements [`Decide`]. The engine calls it with the field's state, recent readings
//! and the forecast, and gets back a [`Proposal`] that the safety guard checks afterwards.
//! The rule-based [`IrrigationBaseline`] is the v1 model and the fallback whenever an ML model
//! fails or times out (tech spec §7).

pub mod agronomy;
pub mod outbreak;
pub mod weather;

use chrono::NaiveDate;
use farm_common::model::{FieldState, ForecastHour, Proposal};

pub use agronomy::Target;

/// Inputs available to a model for one evaluation.
pub struct DecisionInput<'a> {
    pub state: &'a FieldState,
    /// Soil-moisture readings, newest first (percent).
    pub moisture_recent: &'a [f32],
    /// Hourly forecast for the field's grid cell, oldest first.
    pub forecast: &'a [ForecastHour],
    /// Field area in hectares, used to size the water amount.
    pub area_ha: f32,
    pub planting_date: Option<NaiveDate>,
    pub soil_type: Option<&'a str>,
    /// The field's local date, for the crop stage.
    pub today: NaiveDate,
}

impl DecisionInput<'_> {
    /// The crop stage, moisture band and root depth that apply today.
    pub fn target(&self) -> Target {
        agronomy::target(
            &agronomy::FieldFacts {
                crop: &self.state.crop,
                stage: &self.state.stage,
                planting_date: self.planting_date,
                soil_type: self.soil_type,
                thresholds: &self.state.thresholds,
            },
            self.today,
        )
    }
}

pub trait Decide: Send + Sync {
    fn version(&self) -> &'static str;
    fn decide(&self, input: &DecisionInput<'_>) -> Proposal;
}

/// Agronomic rules (UC-1): water when moisture is under the crop stage's band and the rain coming
/// will not refill the root zone; the amount refills it to the top of the band.
#[derive(Debug, Clone)]
pub struct IrrigationBaseline {
    /// Rain in the next 12 h (mm) that makes irrigation unnecessary (the guard's rain rule).
    pub rain_skip_mm: f32,
    /// Share of forecast rain that reaches the root zone (the rest runs off or evaporates).
    pub rain_effective: f32,
    /// Share of applied water that reaches the root zone (surface and hose irrigation).
    pub efficiency: f32,
}

impl Default for IrrigationBaseline {
    fn default() -> Self {
        Self {
            rain_skip_mm: 10.0,
            rain_effective: 0.8,
            efficiency: 0.8,
        }
    }
}

/// Litres in one millimetre of water over one hectare.
const LITRES_PER_MM_HA: f32 = 10_000.0;

impl Decide for IrrigationBaseline {
    fn version(&self) -> &'static str {
        "irrigation-rules@1.0.0"
    }

    fn decide(&self, input: &DecisionInput<'_>) -> Proposal {
        let Some(&moisture) = input.moisture_recent.first() else {
            return Proposal::Wait {
                confidence: 0.3,
                reason: "No recent soil reading.".into(),
            };
        };
        let t = input.target();
        let crop = capitalized(&input.state.crop);
        let band = format!("{:.0}–{:.0}%", t.low, t.high);
        let rain = |hours| -> f32 { input.forecast.iter().take(hours).map(|h| h.rain_mm).sum() };

        if moisture >= t.low {
            return Proposal::Wait {
                confidence: 0.9,
                reason: format!(
                    "Soil moisture is {moisture:.0}%. {crop} at {} needs {band}, so there is enough water.",
                    t.stage
                ),
            };
        }
        let rain_12h = rain(12);
        if rain_12h >= self.rain_skip_mm {
            return Proposal::Wait {
                confidence: 0.8,
                reason: format!(
                    "Moisture is {moisture:.0}%, but {rain_12h:.0} mm of rain is forecast in 12 hours."
                ),
            };
        }

        // Water to refill the root zone to the top of the band, in mm at the root zone.
        let need_mm = (t.high - moisture) / 100.0 * t.root_mm;
        let rain_24h = rain(24);
        if rain_24h * self.rain_effective >= need_mm {
            return Proposal::Wait {
                confidence: 0.75,
                reason: format!(
                    "Moisture is {moisture:.0}%, but the {rain_24h:.0} mm of rain forecast in the next day will cover it."
                ),
            };
        }
        let applied_mm = (need_mm - rain_24h * self.rain_effective) / self.efficiency;
        let litres =
            ((applied_mm * input.area_ha * LITRES_PER_MM_HA / 100.0).round() * 100.0).max(100.0);

        let dry_hours = input
            .forecast
            .iter()
            .take_while(|h| h.rain_mm < 1.0)
            .count();
        Proposal::Irrigate {
            litres,
            confidence: self.confidence(input, moisture, &t),
            reason: format!(
                "Soil moisture is {moisture:.0}%. {crop} at {} needs {band}. No rain is forecast for {} days.",
                t.stage,
                dry_hours / 24
            ),
        }
    }
}

/// "rice" → "Rice", to start a sentence.
fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

impl IrrigationBaseline {
    /// How sure the advice to water is: more with a sensor history that agrees (moisture
    /// falling), a full day of forecast and a clear deficit; less on one manual reading.
    fn confidence(&self, input: &DecisionInput<'_>, moisture: f32, t: &Target) -> f32 {
        let readings = input.moisture_recent;
        let mut c: f32 = 0.75;
        if readings.len() >= 3 && readings.windows(2).all(|w| w[0] <= w[1]) {
            c += 0.1;
        }
        if readings.len() < 2 {
            c -= 0.15;
        }
        if input.forecast.len() >= 24 {
            c += 0.05;
        }
        if t.low - moisture >= 5.0 {
            c += 0.05;
        }
        c.clamp(0.5, 0.95)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use std::collections::HashMap;

    fn state() -> FieldState {
        FieldState {
            field_id: Default::default(),
            farm_id: None,
            farmer_id: None,
            crop: "rice".into(),
            stage: "tillering".into(),
            grid_cell: "c1".into(),
            soil_moisture: Some(18.0),
            last_reading_at: None,
            last_decision: None,
            last_decision_id: None,
            hold: None,
            automation_enabled: false,
            auto_threshold: 0.85,
            max_litres_day: 4000.0,
            thresholds: HashMap::new(),
            weather_alerts: Default::default(),
            outbreak_alerts: Default::default(),
        }
    }

    fn forecast(rain_per_hour: f32, hours: usize) -> Vec<ForecastHour> {
        (0..hours)
            .map(|h| ForecastHour {
                hour: Utc::now() + Duration::hours(h as i64),
                rain_mm: rain_per_hour,
                temp_c: 31.0,
                humidity: 70.0,
                wind_kmh: 9.0,
                weather_code: None,
            })
            .collect()
    }

    fn decide(s: &FieldState, moisture: &[f32], f: &[ForecastHour], area_ha: f32) -> Proposal {
        IrrigationBaseline::default().decide(&DecisionInput {
            state: s,
            moisture_recent: moisture,
            forecast: f,
            area_ha,
            planting_date: None,
            soil_type: None,
            today: Utc::now().date_naive(),
        })
    }

    #[test]
    fn refills_the_root_zone_when_dry_and_no_rain() {
        let s = state();
        let f = forecast(0.0, 72);
        let p = decide(&s, &[18.0, 20.0, 23.0], &f, 2.1);
        let Proposal::Irrigate {
            litres,
            confidence,
            reason,
        } = p
        else {
            panic!("expected irrigate, got {p:?}");
        };
        // Tillering rice: refill 18% → 35% over a 200 mm root zone = 34 mm, at 80% efficiency
        // 42.5 mm, on 2.1 ha.
        assert_eq!(litres, 892_500.0);
        assert!(
            confidence > 0.9,
            "falling, full forecast, clear deficit: {confidence}"
        );
        assert_eq!(
            reason,
            "Soil moisture is 18%. Rice at tillering needs 25–35%. No rain is forecast for 3 days."
        );
    }

    #[test]
    fn rain_in_the_next_day_counts_against_the_need() {
        let s = state();
        // 0.7 mm/h: 8.4 mm in 12 h (under the 10 mm rule), 13.44 mm effective in 24 h.
        let p = decide(&s, &[18.0, 20.0, 23.0], &forecast(0.7, 24), 1.0);
        let Proposal::Irrigate { litres, .. } = p else {
            panic!("expected irrigate, got {p:?}");
        };
        assert_eq!(litres, 257_000.0, "(34 - 13.44) / 0.8 mm on 1 ha");

        // Dry tonight, 36 mm tomorrow: covers the 22 mm a 24% field needs.
        let mut f = forecast(0.0, 24);
        for h in &mut f[12..] {
            h.rain_mm = 3.0;
        }
        let p = decide(&s, &[24.0], &f, 1.0);
        assert_eq!(p.kind(), "wait", "{p:?}");
    }

    #[test]
    fn waits_when_heavy_rain_is_coming() {
        let s = state();
        let p = decide(&s, &[18.0], &forecast(2.0, 24), 2.1);
        assert_eq!(p.kind(), "wait");
    }

    #[test]
    fn waits_when_moist_enough_for_the_stage() {
        let s = state();
        let p = decide(&s, &[30.0], &[], 2.1);
        assert_eq!(p.kind(), "wait");
        // The same 27% is dry for rice at flowering (32–42%).
        let flowering = FieldState {
            stage: "flowering".into(),
            ..state()
        };
        assert_eq!(
            decide(&flowering, &[27.0], &forecast(0.0, 72), 1.0).kind(),
            "irrigate"
        );
        assert_eq!(decide(&s, &[27.0], &forecast(0.0, 72), 1.0).kind(), "wait");
    }

    #[test]
    fn one_manual_reading_is_less_certain() {
        let s = state();
        let f = forecast(0.0, 72);
        let c = |p: Proposal| p.confidence();
        let sensor = c(decide(&s, &[18.0, 20.0, 23.0], &f, 1.0));
        let manual = c(decide(&s, &[18.0], &f, 1.0));
        assert!(manual < sensor && manual < 0.85, "{manual} vs {sensor}");
    }
}
