//! What to tell a farmer about severe weather coming to their field (UC-4): a short headline and
//! the protective actions for their crop. Detection is in [`farm_common::weather`].

use chrono::{DateTime, Utc};
use farm_common::weather::{Alert, AlertKind};

/// `decision_log.model_version` of weather alerts.
pub const VERSION: &str = "weather-alerts@1.0.0";

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherAdvice {
    /// "Storm and heavy rain in 5 h"; at most 60 characters.
    pub title: String,
    /// What is coming and what to do: "Up to 85 mm of rain in 24 h. Stop watering, …".
    pub body: String,
    /// How sure the forecast is: less the further ahead the weather is.
    pub confidence: f32,
}

/// Advice for `alerts` (at least one; in [`AlertKind`] order) on a field growing `crop`.
pub fn advise(alerts: &[&Alert], crop: &str, now: DateTime<Utc>) -> WeatherAdvice {
    let starts = alerts.iter().map(|a| a.starts_at).min().unwrap_or(now);
    let hours = ((starts - now).num_minutes() + 59).div_euclid(60).max(0);
    let when = if hours <= 1 {
        "now".to_owned()
    } else {
        format!("in {hours} h")
    };
    let names: Vec<&str> = alerts.iter().map(|a| name(a)).collect();
    let title = format!("{} {when}", sentence_case(&list(&names)));

    let rice = crop.trim().eq_ignore_ascii_case("rice");
    let mut facts = Vec::new();
    let mut actions: Vec<&str> = Vec::new();
    for a in alerts {
        let (fact, todo): (String, &[&str]) = match a.kind {
            AlertKind::Storm => (
                if a.hail {
                    format!("Wind up to {:.0} km/h, hail possible.", a.peak)
                } else {
                    format!("Wind up to {:.0} km/h.", a.peak)
                },
                &[
                    "don't spray or fertilise",
                    "tie down covers, nets and tools",
                    "stay out of the field in lightning",
                ],
            ),
            AlertKind::HeavyRain => (
                format!("Up to {:.0} mm of rain in 24 h.", a.peak),
                if rice {
                    &[
                        "stop watering",
                        "open outlets so the paddy does not overflow",
                        "don't spray or fertilise",
                    ]
                } else {
                    &[
                        "stop watering",
                        "clear drains",
                        "pick what is ripe",
                        "don't spray or fertilise",
                    ]
                },
            ),
            AlertKind::Heat => (
                format!("Up to {:.0} °C.", a.peak),
                if rice {
                    &[
                        "keep 3–5 cm of water in the paddy",
                        "don't spray in the midday heat",
                    ]
                } else {
                    &[
                        "water early morning or evening",
                        "don't spray in the midday heat",
                    ]
                },
            ),
        };
        facts.push(fact);
        for t in todo {
            if !actions.contains(t) {
                actions.push(t);
            }
        }
    }
    let body = format!(
        "{} {}.",
        facts.join(" "),
        sentence_case(&actions.join(", "))
    );
    WeatherAdvice {
        title,
        body,
        confidence: match hours {
            0..=12 => 0.9,
            13..=24 => 0.8,
            _ => 0.7,
        },
    }
}

fn name(a: &Alert) -> &'static str {
    match a.kind {
        AlertKind::Storm if a.hail => "storm with hail",
        AlertKind::Storm => "storm",
        AlertKind::HeavyRain => "heavy rain",
        AlertKind::Heat => "extreme heat",
    }
}

/// "a", "a and b", "a, b and c".
fn list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn sentence_case(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 6, 0, 0)
            .single()
            .expect("valid")
    }

    fn alert(kind: AlertKind, in_hours: i64, peak: f32) -> Alert {
        Alert {
            kind,
            starts_at: now() + Duration::hours(in_hours),
            ends_at: now() + Duration::hours(in_hours + 3),
            peak,
            hail: false,
        }
    }

    #[test]
    fn heavy_rain_on_rice() {
        let a = alert(AlertKind::HeavyRain, 9, 84.6);
        let w = advise(&[&a], "rice", now());
        assert_eq!(w.title, "Heavy rain in 9 h");
        assert_eq!(
            w.body,
            "Up to 85 mm of rain in 24 h. Stop watering, open outlets so the paddy does not overflow, don't spray or fertilise."
        );
        assert_eq!(w.confidence, 0.9);
    }

    #[test]
    fn storm_and_rain_together_share_actions() {
        let storm = Alert {
            hail: true,
            ..alert(AlertKind::Storm, 0, 62.0)
        };
        let rain = alert(AlertKind::HeavyRain, 2, 55.0);
        let w = advise(&[&storm, &rain], "chili", now());
        assert_eq!(w.title, "Storm with hail and heavy rain now");
        assert_eq!(
            w.body.matches("spray or fertilise").count(),
            1,
            "{}",
            w.body
        );
        assert!(
            w.body
                .starts_with("Wind up to 62 km/h, hail possible. Up to 55 mm")
        );
        assert!(w.body.contains("pick what is ripe"));
        assert!(w.title.chars().count() <= 60);
    }

    #[test]
    fn heat_advice_depends_on_the_crop() {
        let a = alert(AlertKind::Heat, 30, 39.2);
        let rice = advise(&[&a], "Rice", now());
        assert!(rice.body.contains("3–5 cm of water"), "{}", rice.body);
        let maize = advise(&[&a], "maize", now());
        assert!(maize.body.contains("Water early morning"), "{}", maize.body);
        assert_eq!(
            (rice.title.as_str(), rice.confidence),
            ("Extreme heat in 30 h", 0.7)
        );
    }

    #[test]
    fn three_kinds_read_as_a_list() {
        let all = [
            alert(AlertKind::Storm, 20, 55.0),
            alert(AlertKind::HeavyRain, 14, 60.0),
            alert(AlertKind::Heat, 40, 38.5),
        ];
        let refs: Vec<&Alert> = all.iter().collect();
        let w = advise(&refs, "rice", now());
        assert_eq!(w.title, "Storm, heavy rain and extreme heat in 14 h");
        assert_eq!(w.confidence, 0.8);
    }
}
