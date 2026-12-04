//! When a new forecast is different enough to wake the cell's loops (FR-05).

use chrono::{DateTime, Duration, Timelike, Utc};
use farm_common::model::ForecastHour;

/// Hours ahead compared between the old and new forecast.
pub const WINDOW: Duration = Duration::hours(24);
/// Change in rain over the window that counts.
pub const RAIN_CHANGE_MM: f32 = 5.0;
/// Rain over the window at or above this is "rain expected".
pub const RAIN_EXPECTED_MM: f32 = 1.0;
/// Change in the window's highest or lowest temperature that counts.
pub const TEMP_CHANGE_C: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Summary {
    rain_mm: f32,
    max_c: f32,
    min_c: f32,
}

fn summary(hours: &[ForecastHour], now: DateTime<Utc>) -> Option<Summary> {
    let from = now
        .with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(now);
    let window = hours
        .iter()
        .filter(|h| h.hour >= from && h.hour < from + WINDOW);
    window.fold(None, |acc: Option<Summary>, h| {
        Some(match acc {
            None => Summary {
                rain_mm: h.rain_mm,
                max_c: h.temp_c,
                min_c: h.temp_c,
            },
            Some(s) => Summary {
                rain_mm: s.rain_mm + h.rain_mm,
                max_c: s.max_c.max(h.temp_c),
                min_c: s.min_c.min(h.temp_c),
            },
        })
    })
}

/// Why `next` should wake the loops, or `None` if it says about the same as `previous` for the
/// next 24 hours. With no usable previous forecast, the first one always wakes them.
pub fn wake_reason(
    previous: Option<&[ForecastHour]>,
    next: &[ForecastHour],
    now: DateTime<Utc>,
) -> Option<&'static str> {
    let new = summary(next, now)?;
    let Some(old) = previous.and_then(|p| summary(p, now)) else {
        return Some("first");
    };
    let expected = |s: &Summary| s.rain_mm >= RAIN_EXPECTED_MM;
    if expected(&old) != expected(&new) {
        return Some(if expected(&new) {
            "rain_expected"
        } else {
            "rain_cleared"
        });
    }
    if (new.rain_mm - old.rain_mm).abs() >= RAIN_CHANGE_MM {
        return Some("rain_amount");
    }
    if (new.max_c - old.max_c).abs() >= TEMP_CHANGE_C
        || (new.min_c - old.min_c).abs() >= TEMP_CHANGE_C
    {
        return Some("temperature");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, 6, 20, 0)
            .single()
            .expect("valid")
    }

    fn hours(rain: f32, temp: f32) -> Vec<ForecastHour> {
        let start = now() - Duration::minutes(20);
        (0..48)
            .map(|i| ForecastHour {
                hour: start + Duration::hours(i),
                rain_mm: rain,
                temp_c: temp,
                humidity: 70.0,
                wind_kmh: 5.0,
                weather_code: None,
            })
            .collect()
    }

    #[test]
    fn first_forecast_wakes() {
        assert_eq!(wake_reason(None, &hours(0.0, 30.0), now()), Some("first"));
        assert_eq!(
            wake_reason(Some(&[]), &hours(0.0, 30.0), now()),
            Some("first")
        );
        assert_eq!(wake_reason(None, &[], now()), None, "nothing new to say");
    }

    #[test]
    fn small_changes_do_not_wake() {
        let old = hours(0.0, 30.0);
        assert_eq!(wake_reason(Some(&old), &hours(0.0, 31.0), now()), None);
        let wet = hours(0.5, 30.0); // 12 mm over 24 h
        assert_eq!(wake_reason(Some(&wet), &hours(0.6, 30.0), now()), None);
    }

    #[test]
    fn rain_starting_stopping_or_growing_wakes() {
        let dry = hours(0.0, 30.0);
        let wet = hours(0.5, 30.0);
        assert_eq!(wake_reason(Some(&dry), &wet, now()), Some("rain_expected"));
        assert_eq!(wake_reason(Some(&wet), &dry, now()), Some("rain_cleared"));
        assert_eq!(
            wake_reason(Some(&wet), &hours(1.0, 30.0), now()),
            Some("rain_amount")
        );
    }

    #[test]
    fn temperature_swings_wake() {
        assert_eq!(
            wake_reason(Some(&hours(0.0, 30.0)), &hours(0.0, 34.0), now()),
            Some("temperature")
        );
    }

    #[test]
    fn only_the_next_24_hours_count() {
        let old = hours(0.0, 30.0);
        let mut new = hours(0.0, 30.0);
        for h in new.iter_mut().skip(24) {
            h.rain_mm = 10.0; // rain the day after tomorrow
        }
        assert_eq!(wake_reason(Some(&old), &new, now()), None);
    }
}
