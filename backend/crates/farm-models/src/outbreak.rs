//! What to tell a farmer about a pest reported on their crop nearby (card #30). Which reports
//! count is decided in [`farm_common::outbreak::warnings`].

use farm_common::outbreak::Warning;

/// `decision_log.model_version` of outbreak warnings.
pub const VERSION: &str = "outbreak-alerts@1.0.0";

#[derive(Debug, Clone, PartialEq)]
pub struct OutbreakAdvice {
    /// "Brown planthopper reported nearby"; at most 60 characters once the feed clips it.
    pub title: String,
    /// Where it was found and what to do.
    pub body: String,
    /// The surest report's confidence (1 when an agronomist confirmed it).
    pub confidence: f32,
}

/// Advice for `warnings` (at least one) on a field growing `crop`.
pub fn advise(warnings: &[Warning], crop: &str) -> OutbreakAdvice {
    let names: Vec<&str> = warnings.iter().map(|w| w.pest.as_str()).collect();
    let pests = list(&names);
    let here = warnings.iter().any(|w| w.on_this_field);
    let crop = crop.trim().to_lowercase();
    let title = if here {
        format!("{pests} found on your field")
    } else {
        format!("{pests} reported nearby")
    };
    let nearest = warnings
        .iter()
        .filter(|w| !w.on_this_field)
        .filter_map(|w| w.nearest_km)
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.min(b))));
    let found = match (here, nearest) {
        (true, _) => format!("Confirmed on this {crop} field."),
        (false, Some(km)) if km < 10.0 => {
            format!("Confirmed on {crop} fields within 10 km of yours.")
        }
        (false, Some(km)) => format!(
            "Confirmed on {crop} fields about {} km from yours.",
            ((km / 5.0).round() * 5.0) as i64
        ),
        (false, None) => format!("Confirmed on {crop} fields in your area."),
    };
    let todo = if here {
        "Ask your agronomist what to do before spraying."
    } else {
        "Check your plants today and ask your agronomist before spraying."
    };
    OutbreakAdvice {
        title,
        body: format!("{found} {todo}"),
        confidence: warnings.iter().map(|w| w.confidence).fold(0.0, f32::max),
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

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn warning(pest: &str, km: Option<f64>, here: bool) -> Warning {
        Warning {
            pest: pest.into(),
            key: pest.to_lowercase(),
            newest: Utc::now(),
            on_this_field: here,
            nearest_km: km,
            confidence: 1.0,
        }
    }

    #[test]
    fn nearby_with_rounded_distance() {
        let a = advise(&[warning("Brown planthopper", Some(13.2), false)], "Rice");
        assert_eq!(a.title, "Brown planthopper reported nearby");
        assert_eq!(
            a.body,
            "Confirmed on rice fields about 15 km from yours. Check your plants today and ask your agronomist before spraying."
        );
        assert_eq!(a.confidence, 1.0);
        let close = advise(&[warning("Rice blast", Some(3.0), false)], "rice");
        assert!(
            close
                .body
                .starts_with("Confirmed on rice fields within 10 km"),
            "{}",
            close.body
        );
    }

    #[test]
    fn on_this_field_and_several_pests() {
        let a = advise(
            &[
                warning("Rice blast", Some(20.0), false),
                warning("Stem borer", Some(0.0), true),
            ],
            "rice",
        );
        assert_eq!(a.title, "Rice blast and Stem borer found on your field");
        assert!(
            a.body.starts_with("Confirmed on this rice field."),
            "{}",
            a.body
        );
    }
}
