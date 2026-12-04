//! Open-Meteo forecast API: hourly rain, temperature, humidity, wind and weather code for many
//! points per call.
//! <https://open-meteo.com/en/docs>

use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::DateTime;
use farm_common::{Secret, WeatherConfig, model::ForecastHour};
use serde::Deserialize;

/// Hours of forecast kept per pull (`weather_by_cell`, Q5 reads 48).
pub const HOURS: u32 = 48;
const HOURLY: &str =
    "precipitation,temperature_2m,relative_humidity_2m,wind_speed_10m,weather_code";

pub struct OpenMeteo {
    http: reqwest::Client,
    url: String,
    key: Option<Secret>,
}

impl OpenMeteo {
    pub fn new(cfg: &WeatherConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("farm-weather/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            url: cfg.api_url.clone(),
            key: cfg.api_key.clone(),
        })
    }

    /// The next [`HOURS`] hours for each `(lat, lon)`, in the same order.
    pub async fn fetch(&self, points: &[(f64, f64)]) -> Result<Vec<Vec<ForecastHour>>> {
        if points.is_empty() {
            return Ok(Vec::new());
        }
        let join = |f: fn(&(f64, f64)) -> f64| {
            points
                .iter()
                .map(|p| format!("{:.4}", f(p)))
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut query = vec![
            ("latitude", join(|p| p.0)),
            ("longitude", join(|p| p.1)),
            ("hourly", HOURLY.to_owned()),
            ("forecast_hours", HOURS.to_string()),
            ("timeformat", "unixtime".to_owned()),
            ("timezone", "GMT".to_owned()),
            ("wind_speed_unit", "kmh".to_owned()),
        ];
        if let Some(key) = &self.key {
            query.push(("apikey", key.expose().to_owned()));
        }
        // Errors drop the URL: it carries the API key.
        let res = self
            .http
            .get(&self.url)
            .query(&query)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Open-Meteo request failed")?;
        let status = res.status();
        let body = res
            .bytes()
            .await
            .map_err(reqwest::Error::without_url)
            .context("Open-Meteo response failed")?;
        if !status.is_success() {
            let reason = serde_json::from_slice::<ApiError>(&body)
                .map(|e| e.reason)
                .unwrap_or_else(|_| String::from_utf8_lossy(&body).chars().take(200).collect());
            bail!("Open-Meteo answered {status}: {reason}");
        }
        parse(&body, points.len())
    }
}

#[derive(Deserialize)]
struct ApiError {
    reason: String,
}

/// One location's object, or a list of them when several points were asked for.
#[derive(Deserialize)]
#[serde(untagged)]
enum Body {
    Many(Vec<Location>),
    One(Location),
}

#[derive(Deserialize)]
struct Location {
    hourly: Hourly,
}

#[derive(Deserialize)]
struct Hourly {
    time: Vec<i64>,
    precipitation: Vec<Option<f32>>,
    temperature_2m: Vec<Option<f32>>,
    relative_humidity_2m: Vec<Option<f32>>,
    wind_speed_10m: Vec<Option<f32>>,
    /// Absent from a response that did not ask for it: every hour's code is then unknown.
    #[serde(default)]
    weather_code: Vec<Option<i16>>,
}

/// Parses a response for `expected` points. Hours missing rain or temperature are dropped.
pub fn parse(body: &[u8], expected: usize) -> Result<Vec<Vec<ForecastHour>>> {
    let locations =
        match serde_json::from_slice::<Body>(body).context("unexpected Open-Meteo JSON")? {
            Body::Many(v) => v,
            Body::One(l) => vec![l],
        };
    if locations.len() != expected {
        bail!(
            "Open-Meteo returned {} locations for {expected} points",
            locations.len()
        );
    }
    locations
        .into_iter()
        .map(|Location { hourly: h }| {
            let n = h.time.len();
            if [
                h.precipitation.len(),
                h.temperature_2m.len(),
                h.relative_humidity_2m.len(),
                h.wind_speed_10m.len(),
            ]
            .iter()
            .any(|&len| len != n)
                || !(h.weather_code.is_empty() || h.weather_code.len() == n)
            {
                bail!("Open-Meteo hourly arrays have different lengths");
            }
            Ok((0..n)
                .filter_map(|i| {
                    Some(ForecastHour {
                        hour: DateTime::from_timestamp(h.time[i], 0)?,
                        rain_mm: h.precipitation[i]?,
                        temp_c: h.temperature_2m[i]?,
                        humidity: h.relative_humidity_2m[i].unwrap_or_default(),
                        wind_kmh: h.wind_speed_10m[i].unwrap_or_default(),
                        weather_code: h.weather_code.get(i).copied().flatten(),
                    })
                })
                .collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"{"latitude":11.55,"longitude":104.95,"hourly_units":{"time":"unixtime"},
        "hourly":{"time":[1764633600,1764637200,1764640800],
        "precipitation":[0.0,1.2,null],"temperature_2m":[27.5,26.0,25.1],
        "relative_humidity_2m":[70,82,null],"wind_speed_10m":[5.4,null,3.0]}}"#;

    #[test]
    fn parses_one_location_and_drops_incomplete_hours() {
        let f = parse(ONE.as_bytes(), 1).expect("valid");
        assert_eq!(f.len(), 1);
        let hours = &f[0];
        assert_eq!(hours.len(), 2, "the hour with no rain value is dropped");
        assert_eq!(hours[1].hour.timestamp(), 1_764_637_200);
        assert_eq!(hours[1].rain_mm, 1.2);
        assert_eq!(hours[1].humidity, 82.0);
        assert_eq!(hours[1].wind_kmh, 0.0, "missing wind reads as calm");
        assert_eq!(hours[1].weather_code, None, "no codes asked for");
    }

    #[test]
    fn parses_weather_codes() {
        let with = ONE.replace(
            r#""wind_speed_10m":[5.4,null,3.0]"#,
            r#""wind_speed_10m":[5.4,null,3.0],"weather_code":[2,null,61]"#,
        );
        let f = parse(with.as_bytes(), 1).expect("valid");
        let codes: Vec<_> = f[0].iter().map(|h| h.weather_code).collect();
        assert_eq!(codes, [Some(2), None]);
        let ragged = with.replace("[2,null,61]", "[2]");
        assert!(parse(ragged.as_bytes(), 1).is_err());
    }

    #[test]
    fn parses_several_locations_in_order() {
        let many = format!("[{ONE},{}]", ONE.replace("27.5", "30.0"));
        let f = parse(many.as_bytes(), 2).expect("valid");
        assert_eq!(f[0][0].temp_c, 27.5);
        assert_eq!(f[1][0].temp_c, 30.0);
        assert!(parse(many.as_bytes(), 3).is_err(), "count must match");
    }

    #[test]
    fn rejects_malformed_bodies() {
        assert!(parse(b"{\"error\":true,\"reason\":\"x\"}", 1).is_err());
        let ragged = ONE.replace("[27.5,26.0,25.1]", "[27.5]");
        assert!(parse(ragged.as_bytes(), 1).is_err());
    }
}
