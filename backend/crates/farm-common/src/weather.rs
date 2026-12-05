//! Severe weather in a cell's forecast (UC-4, tech spec §3.9).
//!
//! [`severe`] looks at the next [`HORIZON`] of a forecast and returns one [`Alert`] per kind of
//! severe weather in it. The weather puller uses it to wake a cell's loops at once when severe
//! weather appears; each loop uses it to tell its farmer, once per event.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::model::ForecastHour;

/// How far ahead severe weather is looked for.
pub const HORIZON: Duration = Duration::hours(48);
/// Rain over any 24 hours at or above this is heavy rain (the usual "heavy rain" day in the
/// tropics, e.g. Cambodia's MOWRAM warnings).
pub const HEAVY_RAIN_24H_MM: f32 = 50.0;
/// Rain in one hour at or above this is heavy rain too (flash floods).
pub const HEAVY_RAIN_1H_MM: f32 = 20.0;
/// Wind (10 m, hourly mean) at or above this is a storm: branches break, covers and light
/// structures blow away.
pub const STORM_WIND_KMH: f32 = 50.0;
/// Temperature at or above this is extreme heat: rice at flowering loses grain above about 35 °C.
pub const HEAT_C: f32 = 38.0;
/// WMO weather codes for thunderstorms; 96 and 99 with hail.
const THUNDERSTORM: [i16; 3] = [95, 96, 99];
const HAIL: [i16; 2] = [96, 99];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    /// Thunderstorm, hail or strong wind.
    Storm,
    HeavyRain,
    Heat,
}

impl AlertKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Storm => "storm",
            Self::HeavyRain => "heavy_rain",
            Self::Heat => "heat",
        }
    }
}

/// One kind of severe weather in a forecast.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub kind: AlertKind,
    /// The first hour it is severe.
    pub starts_at: DateTime<Utc>,
    /// The end of the last hour it is severe.
    pub ends_at: DateTime<Utc>,
    /// Heavy rain: the most rain in 24 hours, mm. Storm: the strongest wind, km/h. Heat: the
    /// highest temperature, °C.
    pub peak: f32,
    /// Storm: hail is forecast.
    #[serde(default)]
    pub hail: bool,
}

/// The severe weather in the next [`HORIZON`] of `hours` (hourly, oldest first), one alert per
/// kind, in [`AlertKind`] order.
pub fn severe(hours: &[ForecastHour], now: DateTime<Utc>) -> Vec<Alert> {
    let from = now - Duration::hours(1);
    let ahead: Vec<&ForecastHour> = hours
        .iter()
        .filter(|h| h.hour > from && h.hour < now + HORIZON)
        .collect();
    let mut out = Vec::new();

    let stormy = |h: &&ForecastHour| {
        h.wind_kmh >= STORM_WIND_KMH || h.weather_code.is_some_and(|c| THUNDERSTORM.contains(&c))
    };
    if let Some(span) = span(&ahead, stormy) {
        out.push(Alert {
            kind: AlertKind::Storm,
            peak: ahead.iter().map(|h| h.wind_kmh).fold(0.0, f32::max),
            hail: ahead
                .iter()
                .any(|h| h.weather_code.is_some_and(|c| HAIL.contains(&c))),
            ..span.alert(AlertKind::Storm)
        });
    }

    // The wettest 24 hours, and whether any one hour is a downpour.
    let wettest = (0..ahead.len())
        .map(|i| ahead[i..].iter().take(24).map(|h| h.rain_mm).sum::<f32>())
        .fold(0.0, f32::max);
    let downpour = ahead.iter().any(|h| h.rain_mm >= HEAVY_RAIN_1H_MM);
    if wettest >= HEAVY_RAIN_24H_MM || downpour {
        // From the first to the last hour with real rain.
        if let Some(span) = span(&ahead, |h| h.rain_mm >= 1.0) {
            out.push(Alert {
                peak: wettest,
                ..span.alert(AlertKind::HeavyRain)
            });
        }
    }

    if let Some(span) = span(&ahead, |h| h.temp_c >= HEAT_C) {
        out.push(Alert {
            peak: ahead.iter().map(|h| h.temp_c).fold(f32::MIN, f32::max),
            ..span.alert(AlertKind::Heat)
        });
    }
    out
}

struct Span {
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
}

impl Span {
    fn alert(&self, kind: AlertKind) -> Alert {
        Alert {
            kind,
            starts_at: self.starts_at,
            ends_at: self.ends_at,
            peak: 0.0,
            hail: false,
        }
    }
}

/// From the first to the end of the last hour that is `bad`.
fn span(hours: &[&ForecastHour], bad: impl Fn(&&ForecastHour) -> bool) -> Option<Span> {
    let first = hours.iter().find(|h| bad(h))?;
    let last = hours.iter().rev().find(|h| bad(h))?;
    Some(Span {
        starts_at: first.hour,
        ends_at: last.hour + Duration::hours(1),
    })
}

/// The alerts the farmer has not been told about: a kind they were told about counts as told
/// while its event lasts (`told[kind]` is when that event ends). A new event of the same kind,
/// starting after the last one ended, is told again.
pub fn untold<'a>(
    alerts: &'a [Alert],
    told: &std::collections::HashMap<String, DateTime<Utc>>,
) -> Vec<&'a Alert> {
    alerts
        .iter()
        .filter(|a| {
            told.get(a.kind.as_str())
                .is_none_or(|until| a.starts_at >= *until)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::TimeZone;

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 6, 0, 0)
            .single()
            .expect("valid")
    }

    /// 48 calm hours from now.
    fn calm() -> Vec<ForecastHour> {
        (0..48)
            .map(|i| ForecastHour {
                hour: now() + Duration::hours(i),
                rain_mm: 0.0,
                temp_c: 30.0,
                humidity: 70.0,
                wind_kmh: 10.0,
                weather_code: Some(1),
            })
            .collect()
    }

    #[test]
    fn calm_weather_is_not_severe() {
        assert!(severe(&calm(), now()).is_empty());
        let mut showers = calm();
        for h in &mut showers[..12] {
            h.rain_mm = 3.0; // 36 mm: wet, not severe
        }
        assert!(severe(&showers, now()).is_empty());
    }

    #[test]
    fn heavy_rain_over_a_day_or_in_one_hour() {
        let mut wet = calm();
        for h in &mut wet[10..20] {
            h.rain_mm = 6.0; // 60 mm in 10 hours
        }
        let alerts = severe(&wet, now());
        assert_eq!(alerts.len(), 1);
        let a = &alerts[0];
        assert_eq!(a.kind, AlertKind::HeavyRain);
        assert_eq!(a.peak, 60.0);
        assert_eq!(
            (a.starts_at, a.ends_at),
            (now() + Duration::hours(10), now() + Duration::hours(20))
        );

        let mut burst = calm();
        burst[5].rain_mm = 25.0;
        assert_eq!(severe(&burst, now())[0].kind, AlertKind::HeavyRain);
    }

    #[test]
    fn storms_by_wind_or_thunder_and_hail() {
        let mut windy = calm();
        windy[3].wind_kmh = 55.0;
        let a = &severe(&windy, now())[0];
        assert_eq!((a.kind, a.peak, a.hail), (AlertKind::Storm, 55.0, false));

        let mut hail = calm();
        hail[30].weather_code = Some(96);
        let a = &severe(&hail, now())[0];
        assert_eq!((a.kind, a.hail), (AlertKind::Storm, true));
        assert_eq!(a.starts_at, now() + Duration::hours(30));
    }

    #[test]
    fn extreme_heat() {
        let mut hot = calm();
        hot[8].temp_c = 39.5;
        hot[9].temp_c = 38.0;
        let a = &severe(&hot, now())[0];
        assert_eq!((a.kind, a.peak), (AlertKind::Heat, 39.5));
        assert_eq!(a.ends_at, now() + Duration::hours(10));
    }

    #[test]
    fn only_the_next_48_hours_count() {
        let mut later = calm();
        later.push(ForecastHour {
            hour: now() + Duration::hours(50),
            wind_kmh: 80.0,
            ..later[0].clone()
        });
        assert!(severe(&later, now()).is_empty());
        // The hour in progress counts; hours already over do not.
        let mut past = calm();
        past.insert(
            0,
            ForecastHour {
                hour: now() - Duration::hours(2),
                temp_c: 41.0,
                ..past[0].clone()
            },
        );
        assert!(severe(&past, now()).is_empty());
    }

    #[test]
    fn several_kinds_at_once_in_order() {
        let mut bad = calm();
        bad[4].weather_code = Some(95);
        bad[4].rain_mm = 30.0;
        bad[20].temp_c = 40.0;
        let kinds: Vec<_> = severe(&bad, now()).iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            [AlertKind::Storm, AlertKind::HeavyRain, AlertKind::Heat]
        );
    }

    #[test]
    fn each_event_is_told_once() {
        let mut stormy = calm();
        stormy[6].wind_kmh = 60.0;
        let alerts = severe(&stormy, now());
        let mut told = HashMap::new();
        assert_eq!(untold(&alerts, &told).len(), 1);

        // Told: the same storm, still forecast an hour later, is not told again.
        told.insert("storm".to_owned(), alerts[0].ends_at);
        assert!(untold(&alerts, &told).is_empty());
        // A storm after that one ended is a new event.
        let mut next = calm();
        next[20].wind_kmh = 60.0;
        assert_eq!(untold(&severe(&next, now()), &told).len(), 1);
        // Telling about a storm says nothing about heat.
        let mut hot = calm();
        hot[2].temp_c = 39.0;
        assert_eq!(untold(&severe(&hot, now()), &told).len(), 1);
    }
}
