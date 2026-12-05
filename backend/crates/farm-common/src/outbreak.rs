//! Pest and disease outbreaks shared between nearby fields (card #30, tech spec §3.8).
//!
//! Confirmed outbreaks are kept by region and ISO week in `outbreaks_by_region`. A field's loop
//! reads its region's last two weeks and warns its farmer of a pest reported on their crop,
//! once per pest per [`RETELL_AFTER`].

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use uuid::Uuid;

use crate::grid::cell_center;

/// Reports older than this are not warned about.
pub const RECENT: Duration = Duration::days(14);
/// A pest the farmer was warned about is warned about again only for a report this much newer.
pub const RETELL_AFTER: Duration = Duration::days(14);

/// The ISO week a date is in, as `outbreaks_by_region.week` keys it: `"2026-W49"`.
pub fn iso_week(day: NaiveDate) -> String {
    let w = day.iso_week();
    format!("{}-W{:02}", w.year(), w.week())
}

/// `weeks` week keys, this week first.
pub fn recent_weeks(today: NaiveDate, weeks: u32) -> Vec<String> {
    (0..weeks)
        .map(|i| iso_week(today - Duration::weeks(i64::from(i))))
        .collect()
}

/// One outbreak as a loop reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outbreak {
    pub reported_at: DateTime<Utc>,
    pub field_id: Option<Uuid>,
    pub pest: String,
    /// The crop it was found on; empty on reports from before V015.
    pub crop: String,
    pub grid_cell: String,
    pub confidence: f32,
}

/// A pest to warn a field's farmer about.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    /// As first reported, e.g. "Brown planthopper".
    pub pest: String,
    /// `field_state.outbreak_alerts`' key: the pest in lower case.
    pub key: String,
    /// The newest report of it.
    pub newest: DateTime<Utc>,
    /// Found on this very field.
    pub on_this_field: bool,
    /// From the field's cell to the nearest report's cell, km (`None` without both cells).
    pub nearest_km: Option<f64>,
    pub confidence: f32,
}

/// What the farmer of `field_id` (growing `crop`, in `grid_cell`) should be warned about:
/// pests reported on the same crop in the last [`RECENT`], not warned about since a report
/// [`RETELL_AFTER`] older than the newest. `told` is `field_state.outbreak_alerts`. Sorted by
/// pest.
pub fn warnings(
    reports: &[Outbreak],
    field_id: Uuid,
    crop: &str,
    grid_cell: &str,
    told: &HashMap<String, DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Vec<Warning> {
    let crop = crop.trim().to_lowercase();
    if crop.is_empty() {
        return Vec::new();
    }
    let mut by_pest: HashMap<String, Warning> = HashMap::new();
    for r in reports {
        if r.crop.trim().to_lowercase() != crop || now - r.reported_at > RECENT {
            continue;
        }
        let key = r.pest.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let km = distance_km(grid_cell, &r.grid_cell);
        let here = r.field_id == Some(field_id);
        let w = by_pest.entry(key.clone()).or_insert_with(|| Warning {
            pest: r.pest.trim().to_owned(),
            key,
            newest: r.reported_at,
            on_this_field: false,
            nearest_km: None,
            confidence: 0.0,
        });
        w.newest = w.newest.max(r.reported_at);
        w.on_this_field |= here;
        w.confidence = w.confidence.max(r.confidence);
        w.nearest_km = match (w.nearest_km, km) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    let mut out: Vec<Warning> = by_pest
        .into_values()
        .filter(|w| {
            told.get(&w.key)
                .is_none_or(|t| w.newest > *t + RETELL_AFTER)
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// Great-circle distance between two cells' middles, km.
pub fn distance_km(a: &str, b: &str) -> Option<f64> {
    let (lat1, lon1) = cell_center(a)?;
    let (lat2, lon2) = cell_center(b)?;
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    Some(2.0 * 6_371.0 * h.sqrt().asin())
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 6, 0, 0)
            .single()
            .expect("valid")
    }

    fn report(pest: &str, crop: &str, cell: &str, days_ago: i64) -> Outbreak {
        Outbreak {
            reported_at: now() - Duration::days(days_ago),
            field_id: Some(Uuid::new_v4()),
            pest: pest.into(),
            crop: crop.into(),
            grid_cell: cell.into(),
            confidence: 1.0,
        }
    }

    #[test]
    fn weeks_are_iso_weeks() {
        let d = |s: &str| s.parse::<NaiveDate>().expect("date");
        assert_eq!(iso_week(d("2026-12-04")), "2026-W49");
        // 1 Jan 2027 is a Friday: still in 2026's last week.
        assert_eq!(iso_week(d("2027-01-01")), "2026-W53");
        assert_eq!(
            recent_weeks(d("2026-12-04"), 3),
            ["2026-W49", "2026-W48", "2026-W47"]
        );
    }

    #[test]
    fn only_recent_reports_on_the_same_crop() {
        let me = Uuid::new_v4();
        let reports = [
            report("Brown planthopper", "rice", "116:1049", 2),
            report("brown planthopper ", "Rice", "115:1050", 1),
            report("Fall armyworm", "maize", "115:1049", 1),
            report("Rice blast", "rice", "115:1049", 20),
            report("Stem borer", "", "115:1049", 1),
        ];
        let w = warnings(&reports, me, "rice", "115:1049", &HashMap::new(), now());
        assert_eq!(w.len(), 1, "{w:?}");
        let bph = &w[0];
        assert_eq!(
            (bph.key.as_str(), bph.on_this_field),
            ("brown planthopper", false)
        );
        assert_eq!(bph.newest, now() - Duration::days(1));
        // 115:1050 is the next cell east: about 11 km at 11.5° N.
        let km = bph.nearest_km.expect("km");
        assert!((10.0..12.0).contains(&km), "{km}");
        assert!(warnings(&reports, me, "", "115:1049", &HashMap::new(), now()).is_empty());
    }

    #[test]
    fn found_on_this_field() {
        let me = Uuid::new_v4();
        let mine = Outbreak {
            field_id: Some(me),
            ..report("Stem borer", "rice", "115:1049", 0)
        };
        let w = warnings(&[mine], me, "rice", "115:1049", &HashMap::new(), now());
        assert!(w[0].on_this_field);
        assert_eq!(w[0].nearest_km, Some(0.0));
    }

    #[test]
    fn told_once_until_a_much_newer_report() {
        let me = Uuid::new_v4();
        let reports = [report("Rice blast", "rice", "115:1049", 3)];
        let told = HashMap::from([("rice blast".to_owned(), now() - Duration::days(2))]);
        assert!(warnings(&reports, me, "rice", "115:1049", &told, now()).is_empty());
        let long_ago = HashMap::from([("rice blast".to_owned(), now() - Duration::days(30))]);
        assert_eq!(
            warnings(&reports, me, "rice", "115:1049", &long_ago, now()).len(),
            1
        );
    }

    #[test]
    fn distances_between_cells() {
        assert_eq!(distance_km("115:1049", "115:1049"), Some(0.0));
        let north = distance_km("115:1049", "125:1049").expect("km");
        assert!((110.0..112.5).contains(&north), "{north}");
        assert_eq!(distance_km("cell-demo", "115:1049"), None);
    }
}
