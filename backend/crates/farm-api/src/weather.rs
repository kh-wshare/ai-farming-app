//! `GET /v1/fields/{field_id}/weather` (FR-05): the weather card on the app's Home. The field's
//! grid cell has one forecast, pulled hourly by `farm-weather`; this answers with the current hour
//! and the rain outlook, so the app does not download 48 hours to show one line.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use chrono::{DateTime, Duration, Utc};
use farm_common::model::ForecastHour;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthUser, Role},
    error::ApiError,
};

/// An hour with at least this much rain (mm) counts as rain: WMO's lower bound for light rain
/// is 0.1 mm/h, and less than half a millimetre does not change what a farmer does.
const RAIN_HOUR_MM: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Clear,
    PartlyCloudy,
    Cloudy,
    Rain,
    Storm,
}

/// The current hour's weather and the rain outlook, as the app's weather card shows it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Weather {
    /// When the forecast was pulled.
    pub forecast_at: DateTime<Utc>,
    /// The forecast hour shown (the one now in progress).
    pub hour: DateTime<Utc>,
    pub temp_c: i32,
    pub condition: Condition,
    pub humidity_pct: i32,
    pub wind_kmh: i32,
    /// Whole days with no rain ahead; 0 when rain comes within a day.
    pub dry_days: i64,
    /// Hours until the first rainy hour, 0 when it is raining now. Absent when the forecast
    /// has no rain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rain_in_hours: Option<i64>,
}

/// The card's weather type for an hour: from its WMO code, or from rain alone for forecasts
/// pulled before codes were stored (V010).
fn condition(h: &ForecastHour) -> Condition {
    match h.weather_code {
        Some(0 | 1) => Condition::Clear,
        Some(2) => Condition::PartlyCloudy,
        // Overcast, fog.
        Some(3 | 45 | 48) => Condition::Cloudy,
        // Drizzle, rain, freezing rain, snow, showers.
        Some(51..=86) => Condition::Rain,
        Some(95..=99) => Condition::Storm,
        _ if h.rain_mm >= RAIN_HOUR_MM => Condition::Rain,
        _ => Condition::PartlyCloudy,
    }
}

/// The weather at `now` from a forecast's hours (oldest first). `None` when the forecast has no
/// hour at or after `now`: it is too old to show.
pub fn summarize(
    forecast_at: DateTime<Utc>,
    hours: &[ForecastHour],
    now: DateTime<Utc>,
) -> Option<Weather> {
    // The hour in progress is the first one that has not ended.
    let start = hours
        .iter()
        .position(|h| h.hour + Duration::hours(1) > now)?;
    let ahead = &hours[start..];
    let current = &ahead[0];
    let rain_in_hours = ahead
        .iter()
        .position(|h| h.rain_mm >= RAIN_HOUR_MM)
        .map(|i| i as i64);
    let dry_hours = rain_in_hours.unwrap_or(ahead.len() as i64);
    Some(Weather {
        forecast_at,
        hour: current.hour,
        temp_c: current.temp_c.round() as i32,
        condition: condition(current),
        humidity_pct: current.humidity.round() as i32,
        wind_kmh: current.wind_kmh.round() as i32,
        dry_days: dry_hours / 24,
        rain_in_hours,
    })
}

pub async fn field_weather(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
) -> Result<Json<Weather>, ApiError> {
    user.require(&[Role::Farmer, Role::Manager, Role::Agronomist])?;
    let field = match app.store.field_state(field_id).await? {
        Some(s) if app.auth.can_see_field(&user, &s).await? => s,
        _ => return Err(ApiError::not_found()),
    };
    let no_forecast = || {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "no_forecast",
            "There is no forecast for this field yet",
        )
    };
    if field.grid_cell.is_empty() {
        return Err(no_forecast());
    }
    let Some((forecast_at, hours)) = app.store.forecast(&field.grid_cell).await? else {
        return Err(no_forecast());
    };
    summarize(forecast_at, &hours, Utc::now())
        .map(Json)
        .ok_or_else(no_forecast)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 4, 0, 0, 0).unwrap() + Duration::hours(hour.into())
    }

    /// 48 dry hours from midnight, 30 °C, with the given code.
    fn forecast(code: Option<i16>) -> Vec<ForecastHour> {
        (0..48)
            .map(|i| ForecastHour {
                hour: at(i),
                rain_mm: 0.0,
                temp_c: 30.4,
                humidity: 63.6,
                wind_kmh: 8.5,
                weather_code: code,
            })
            .collect()
    }

    #[test]
    fn shows_the_hour_in_progress() {
        let hours = forecast(Some(2));
        let now = at(5) + Duration::minutes(40);
        let w = summarize(at(0), &hours, now).expect("weather");
        assert_eq!(w.hour, at(5));
        assert_eq!(
            (w.temp_c, w.humidity_pct, w.wind_kmh),
            (30, 64, 9),
            "rounded"
        );
        assert_eq!(w.condition, Condition::PartlyCloudy);
        assert_eq!(w.rain_in_hours, None);
        assert_eq!(w.dry_days, 1, "43 dry hours left: one whole day");
    }

    #[test]
    fn counts_hours_and_days_to_the_first_rain() {
        let mut hours = forecast(Some(0));
        hours[30].rain_mm = 0.4; // too little to count
        hours[40].rain_mm = 2.0;
        let w = summarize(at(0), &hours, at(2)).expect("weather");
        assert_eq!(w.rain_in_hours, Some(38));
        assert_eq!(w.dry_days, 1);

        let w = summarize(at(0), &hours, at(20)).expect("weather");
        assert_eq!((w.rain_in_hours, w.dry_days), (Some(20), 0));

        let w = summarize(at(0), &hours, at(40)).expect("weather");
        assert_eq!((w.rain_in_hours, w.dry_days), (Some(0), 0), "raining now");
    }

    #[test]
    fn an_old_forecast_is_not_shown() {
        assert_eq!(summarize(at(0), &forecast(None), at(48)), None);
        assert_eq!(summarize(at(0), &[], at(0)), None);
    }

    #[test]
    fn conditions_from_wmo_codes_or_rain() {
        let hour = |code, rain_mm| ForecastHour {
            hour: at(0),
            rain_mm,
            temp_c: 25.0,
            humidity: 80.0,
            wind_kmh: 5.0,
            weather_code: code,
        };
        for (code, want) in [
            (0, Condition::Clear),
            (1, Condition::Clear),
            (2, Condition::PartlyCloudy),
            (3, Condition::Cloudy),
            (45, Condition::Cloudy),
            (61, Condition::Rain),
            (81, Condition::Rain),
            (95, Condition::Storm),
        ] {
            assert_eq!(condition(&hour(Some(code), 0.0)), want, "code {code}");
        }
        assert_eq!(condition(&hour(None, 1.0)), Condition::Rain);
        assert_eq!(condition(&hour(None, 0.0)), Condition::PartlyCloudy);
    }
}
