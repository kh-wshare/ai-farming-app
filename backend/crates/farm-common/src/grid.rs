//! Weather grid cells (about 0.1°, tech spec §4.1): every field in a cell shares one forecast.
//!
//! A cell id is `"<floor(lat×10)>:<floor(lon×10)>"`, e.g. `"115:1049"` for 11.56° N, 104.92° E.

/// Shards of `weather_cells`, so the list of cells is never one unbounded partition.
pub const CELL_SHARDS: i32 = 16;

/// The cell holding `(lat, lon)`.
pub fn cell_for(lat: f64, lon: f64) -> String {
    format!(
        "{}:{}",
        (lat * 10.0).floor() as i32,
        (lon * 10.0).floor() as i32
    )
}

/// `(lat, lon)` of the cell's middle, where its forecast is taken. `None` for an id that is not
/// a cell (test and simulator data use names like `cell-demo`).
pub fn cell_center(cell: &str) -> Option<(f64, f64)> {
    let (lat, lon) = cell.split_once(':')?;
    let (lat, lon): (i32, i32) = (lat.parse().ok()?, lon.parse().ok()?);
    let ok = (-900..900).contains(&lat) && (-1800..1800).contains(&lon);
    ok.then(|| ((f64::from(lat) + 0.5) / 10.0, (f64::from(lon) + 0.5) / 10.0))
}

/// The outbreak region (tech spec §3.8) holding a cell: its whole-degree square, about 110 km
/// across, e.g. `"11:104"` for cell `"115:1049"`. `None` for an id that is not a cell.
pub fn region_of(cell: &str) -> Option<String> {
    let (lat, lon) = cell_center(cell)?;
    Some(format!("{}:{}", lat.floor() as i32, lon.floor() as i32))
}

/// The 100 weather cells of a region (`"11:104"` → `"110:1040"` … `"119:1049"`). Empty for an
/// id that is not a region.
pub fn region_cells(region: &str) -> Vec<String> {
    let Some((lat, lon)) = region.split_once(':') else {
        return Vec::new();
    };
    let (Ok(lat), Ok(lon)) = (lat.parse::<i32>(), lon.parse::<i32>()) else {
        return Vec::new();
    };
    if !(-90..90).contains(&lat) || !(-180..180).contains(&lon) {
        return Vec::new();
    }
    (0..10)
        .flat_map(|i| (0..10).map(move |j| format!("{}:{}", lat * 10 + i, lon * 10 + j)))
        .collect()
}

/// The `weather_cells` shard a cell is listed in (FNV-1a: stable across processes).
pub fn cell_shard(cell: &str) -> i32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in cell.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash % CELL_SHARDS as u32) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_round_down_on_both_hemispheres() {
        assert_eq!(cell_for(11.56, 104.92), "115:1049");
        assert_eq!(cell_for(-0.05, -0.05), "-1:-1");
    }

    #[test]
    fn centers_are_inside_their_cell() {
        for (lat, lon) in [
            (11.56, 104.92),
            (-33.87, 151.21),
            (-0.05, -0.05),
            (89.99, -179.99),
        ] {
            let cell = cell_for(lat, lon);
            let (clat, clon) = cell_center(&cell).expect("center");
            assert_eq!(cell_for(clat, clon), cell, "{lat},{lon}");
        }
        assert_eq!(cell_center("cell-demo"), None);
        assert_eq!(cell_center("900:0"), None);
        assert_eq!(cell_center("1:2:3"), None);
    }

    #[test]
    fn regions_are_whole_degrees() {
        assert_eq!(region_of("115:1049").as_deref(), Some("11:104"));
        assert_eq!(
            region_of(&cell_for(11.99, 104.01)).as_deref(),
            Some("11:104")
        );
        assert_eq!(region_of("-1:-1").as_deref(), Some("-1:-1"));
        assert_eq!(region_of(&cell_for(-0.95, 0.05)).as_deref(), Some("-1:0"));
        assert_eq!(region_of("cell-demo"), None);
        assert_eq!(region_of(""), None);
    }

    #[test]
    fn a_region_has_its_hundred_cells() {
        let cells = region_cells("11:104");
        assert_eq!(cells.len(), 100);
        assert!(cells.contains(&"115:1049".to_owned()));
        assert!(
            cells
                .iter()
                .all(|c| region_of(c).as_deref() == Some("11:104"))
        );
        let south_west = region_cells("-1:-1");
        assert!(
            south_west
                .iter()
                .all(|c| region_of(c).as_deref() == Some("-1:-1")),
            "{south_west:?}"
        );
        assert!(region_cells("region-a").is_empty());
        assert!(region_cells("95:0").is_empty());
    }

    #[test]
    fn shards_are_stable_and_in_range() {
        let s = cell_shard("115:1049");
        assert_eq!(s, 6, "scripts/seed.cql lists the demo cell in shard 6");
        assert!((0..CELL_SHARDS).contains(&s));
    }
}
