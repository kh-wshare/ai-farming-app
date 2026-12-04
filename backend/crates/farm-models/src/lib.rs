//! Decision models.
//!
//! Every model implements [`Decide`]. The engine calls it with the field's state, recent readings
//! and the forecast, and gets back a [`Proposal`] that the safety guard checks afterwards.
//! The rule-based [`IrrigationBaseline`] is the v1 model and the fallback whenever an ML model
//! fails or times out (tech spec §7).

use farm_common::model::{FieldState, ForecastHour, Proposal};

/// Inputs available to a model for one evaluation.
pub struct DecisionInput<'a> {
    pub state: &'a FieldState,
    /// Soil-moisture readings, newest first (percent).
    pub moisture_recent: &'a [f32],
    /// Hourly forecast for the field's grid cell, oldest first.
    pub forecast: &'a [ForecastHour],
    /// Field area in hectares, used to size the water amount.
    pub area_ha: f32,
}

pub trait Decide: Send + Sync {
    fn version(&self) -> &'static str;
    fn decide(&self, input: &DecisionInput<'_>) -> Proposal;
}

/// Agronomic rules: water when moisture is under the stage target and no meaningful rain is coming.
#[derive(Debug, Clone)]
pub struct IrrigationBaseline {
    /// Rain in the next 12 h (mm) that makes irrigation unnecessary.
    pub rain_skip_mm: f32,
    /// Litres needed per hectare per percentage point of moisture deficit.
    pub litres_per_ha_point: f32,
}

impl Default for IrrigationBaseline {
    fn default() -> Self {
        Self {
            rain_skip_mm: 10.0,
            litres_per_ha_point: 80.0,
        }
    }
}

impl Decide for IrrigationBaseline {
    fn version(&self) -> &'static str {
        "irrigation-baseline@0.1.0"
    }

    fn decide(&self, input: &DecisionInput<'_>) -> Proposal {
        let Some(&moisture) = input.moisture_recent.first() else {
            return Proposal::Wait {
                confidence: 0.3,
                reason: "No recent soil reading.".into(),
            };
        };
        let target = input.state.moisture_target_low();
        let rain_12h: f32 = input.forecast.iter().take(12).map(|h| h.rain_mm).sum();

        if moisture >= target {
            return Proposal::Wait {
                confidence: 0.9,
                reason: format!(
                    "Soil moisture is {moisture:.0}%, at or above the {target:.0}% target."
                ),
            };
        }
        if rain_12h >= self.rain_skip_mm {
            return Proposal::Wait {
                confidence: 0.8,
                reason: format!(
                    "Moisture is {moisture:.0}%, but {rain_12h:.0} mm of rain is forecast in 12 hours."
                ),
            };
        }

        let deficit = target - moisture;
        let litres = (deficit * self.litres_per_ha_point * input.area_ha / 50.0).round() * 50.0;
        // More confident when the trend agrees (moisture falling) and several readings exist.
        let falling = input.moisture_recent.len() >= 3
            && input.moisture_recent.windows(2).all(|w| w[0] <= w[1]);
        let confidence = if falling { 0.92 } else { 0.78 };
        let dry_hours = input
            .forecast
            .iter()
            .take_while(|h| h.rain_mm < 1.0)
            .count();

        Proposal::Irrigate {
            litres,
            confidence,
            reason: format!(
                "Soil moisture is {moisture:.0}%, below the {target:.0}% target. No rain is forecast for {} days.",
                dry_hours / 24
            ),
        }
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
            thresholds: HashMap::from([("moisture_low".into(), 25.0)]),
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

    #[test]
    fn irrigates_when_dry_and_no_rain() {
        let s = state();
        let f = forecast(0.0, 72);
        let p = IrrigationBaseline::default().decide(&DecisionInput {
            state: &s,
            moisture_recent: &[18.0, 20.0, 23.0],
            forecast: &f,
            area_ha: 2.1,
        });
        match p {
            Proposal::Irrigate {
                litres,
                confidence,
                reason,
            } => {
                assert!(litres > 0.0);
                assert!(confidence > 0.9);
                assert!(reason.contains("3 days"));
            }
            other => panic!("expected irrigate, got {other:?}"),
        }
    }

    #[test]
    fn waits_when_rain_is_coming() {
        let s = state();
        let f = forecast(2.0, 24);
        let p = IrrigationBaseline::default().decide(&DecisionInput {
            state: &s,
            moisture_recent: &[18.0],
            forecast: &f,
            area_ha: 2.1,
        });
        assert_eq!(p.kind(), "wait");
    }

    #[test]
    fn waits_when_moist_enough() {
        let s = state();
        let p = IrrigationBaseline::default().decide(&DecisionInput {
            state: &s,
            moisture_recent: &[30.0],
            forecast: &[],
            area_ha: 2.1,
        });
        assert_eq!(p.kind(), "wait");
    }
}
