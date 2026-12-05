//! Safety guard (NFR-13, tech spec §3.6).
//!
//! Hard rules that sit outside every model. A model can propose anything; only what passes
//! here may become a device command. The guard never raises a proposal, it only blocks or
//! downgrades it.

use chrono::{DateTime, Duration, Utc};
use farm_common::model::{FieldState, ForecastHour, Proposal, guard};

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Send as a device command (automation on and every rule passed).
    Automate,
    /// Show to the farmer as advice only.
    AdviseOnly { why: &'static str },
    /// Do not act; tell the farmer why.
    Block { why: &'static str },
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Verdict::Automate => guard::AUTOMATE,
            Verdict::AdviseOnly { why } | Verdict::Block { why } => why,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Guard {
    pub max_data_age: Duration,
    pub rain_block_mm_12h: f32,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            max_data_age: Duration::minutes(30),
            rain_block_mm_12h: 10.0,
        }
    }
}

impl Guard {
    /// Runs the checks in the order of [`guard::CHECKS`] and stops at the first that fails; the
    /// API works out which passed from that order.
    pub fn check(
        &self,
        state: &FieldState,
        forecast: &[ForecastHour],
        proposal: &Proposal,
        water_used_today: f32,
        now: DateTime<Utc>,
    ) -> Verdict {
        let Proposal::Irrigate {
            litres, confidence, ..
        } = proposal
        else {
            return Verdict::AdviseOnly {
                why: guard::NOT_AN_ACTION,
            };
        };

        if state.max_litres_day > 0.0 && water_used_today + litres > state.max_litres_day {
            return Verdict::Block {
                why: guard::DAILY_WATER_CAP,
            };
        }
        let rain_12h: f32 = forecast.iter().take(12).map(|h| h.rain_mm).sum();
        if rain_12h >= self.rain_block_mm_12h {
            return Verdict::Block {
                why: guard::RAIN_FORECAST,
            };
        }
        let stale = state
            .last_reading_at
            .is_none_or(|t| now - t > self.max_data_age);
        if stale {
            return Verdict::AdviseOnly {
                why: guard::STALE_DATA,
            };
        }
        if !state.automation_enabled {
            return Verdict::AdviseOnly {
                why: guard::AUTOMATION_OFF,
            };
        }
        if *confidence < state.auto_threshold {
            return Verdict::AdviseOnly {
                why: guard::LOW_CONFIDENCE,
            };
        }
        Verdict::Automate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn state(now: DateTime<Utc>) -> FieldState {
        FieldState {
            field_id: Default::default(),
            farm_id: None,
            farmer_id: None,
            crop: "rice".into(),
            stage: "tillering".into(),
            grid_cell: "c1".into(),
            soil_moisture: Some(18.0),
            last_reading_at: Some(now - Duration::minutes(4)),
            last_decision: None,
            last_decision_id: None,
            hold: None,
            automation_enabled: true,
            auto_threshold: 0.85,
            max_litres_day: 4000.0,
            thresholds: HashMap::new(),
            weather_alerts: Default::default(),
            outbreak_alerts: Default::default(),
        }
    }

    fn irrigate(litres: f32, confidence: f32) -> Proposal {
        Proposal::Irrigate {
            litres,
            confidence,
            reason: String::new(),
        }
    }

    #[test]
    fn automates_when_all_rules_pass() {
        let now = Utc::now();
        assert_eq!(
            Guard::default().check(&state(now), &[], &irrigate(1200.0, 0.92), 0.0, now),
            Verdict::Automate
        );
    }

    #[test]
    fn blocks_over_daily_cap() {
        let now = Utc::now();
        let v = Guard::default().check(&state(now), &[], &irrigate(1200.0, 0.92), 3500.0, now);
        assert_eq!(
            v,
            Verdict::Block {
                why: guard::DAILY_WATER_CAP
            }
        );
    }

    #[test]
    fn advises_only_on_stale_data() {
        let now = Utc::now();
        let mut s = state(now);
        s.last_reading_at = Some(now - Duration::hours(2));
        let v = Guard::default().check(&s, &[], &irrigate(1200.0, 0.92), 0.0, now);
        assert_eq!(
            v,
            Verdict::AdviseOnly {
                why: guard::STALE_DATA
            }
        );
    }

    #[test]
    fn advises_only_below_confidence_threshold() {
        let now = Utc::now();
        let v = Guard::default().check(&state(now), &[], &irrigate(1200.0, 0.7), 0.0, now);
        assert_eq!(
            v,
            Verdict::AdviseOnly {
                why: guard::LOW_CONFIDENCE
            }
        );
    }

    #[test]
    fn blocks_when_heavy_rain_is_forecast() {
        let now = Utc::now();
        let wet: Vec<ForecastHour> = (0..12)
            .map(|h| ForecastHour {
                hour: now + Duration::hours(h),
                rain_mm: 2.0,
                temp_c: 25.0,
                humidity: 70.0,
                wind_kmh: 5.0,
                weather_code: None,
            })
            .collect();
        let v = Guard::default().check(&state(now), &wet, &irrigate(1200.0, 0.92), 0.0, now);
        assert_eq!(
            v,
            Verdict::Block {
                why: guard::RAIN_FORECAST
            }
        );
    }
}
