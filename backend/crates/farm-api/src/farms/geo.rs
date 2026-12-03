//! Field boundaries: `[[lon, lat], …]`, the points of one ring in order (GeoJSON order).

/// A point as `[longitude, latitude]` in degrees.
pub type Point = [f64; 2];

pub const MAX_POINTS: usize = 500;
/// Larger than any one field we expect; catches swapped or garbage coordinates.
pub const MAX_AREA_HA: f64 = 10_000.0;
const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// The ring without a repeated closing point, if it is a usable boundary.
pub fn validate(points: &[Point]) -> Result<Vec<Point>, String> {
    let mut ring = points.to_vec();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() < 3 {
        return Err("boundary needs at least 3 points".into());
    }
    if ring.len() > MAX_POINTS {
        return Err(format!("boundary has more than {MAX_POINTS} points"));
    }
    for (i, [lon, lat]) in ring.iter().enumerate() {
        let ok = lon.is_finite()
            && lat.is_finite()
            && (-180.0..=180.0).contains(lon)
            && (-90.0..=90.0).contains(lat);
        if !ok {
            return Err(format!(
                "boundary point {i} is not [longitude, latitude] in degrees"
            ));
        }
    }
    let area = area_ha(&ring);
    if area <= 0.0001 {
        return Err("boundary encloses no area".into());
    }
    if area > MAX_AREA_HA {
        return Err(format!(
            "boundary encloses {area:.0} ha, more than {MAX_AREA_HA:.0} ha: are longitude and latitude swapped?"
        ));
    }
    Ok(ring)
}

/// `(lat, lon)` of the ring's mean point: close enough to the middle for a field.
pub fn centroid(ring: &[Point]) -> (f64, f64) {
    let n = ring.len().max(1) as f64;
    let (lon, lat) = ring
        .iter()
        .fold((0.0, 0.0), |(x, y), [lon, lat]| (x + lon, y + lat));
    (lat / n, lon / n)
}

/// Area in hectares: shoelace formula on a local equirectangular projection, accurate to well
/// under 1% for field-sized polygons.
pub fn area_ha(ring: &[Point]) -> f64 {
    let (lat0, _) = centroid(ring);
    let kx = EARTH_RADIUS_M * lat0.to_radians().cos();
    let project = |[lon, lat]: Point| (lon.to_radians() * kx, lat.to_radians() * EARTH_RADIUS_M);
    let twice: f64 = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| {
            let ((x1, y1), (x2, y2)) = (project(*a), project(*b));
            x1 * y2 - x2 * y1
        })
        .sum();
    twice.abs() / 2.0 / 10_000.0
}

/// The weather grid cell (about 0.1°, tech spec §4.1) holding `(lat, lon)`: `"<lat×10>:<lon×10>"`
/// rounded down, e.g. `"115:1049"` for 11.56° N, 104.92° E.
pub fn grid_cell(lat: f64, lon: f64) -> String {
    format!(
        "{}:{}",
        (lat * 10.0).floor() as i32,
        (lon * 10.0).floor() as i32
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// About 100 m × 100 m near Phnom Penh.
    fn square() -> Vec<Point> {
        let (lon, lat): (f64, f64) = (104.92, 11.56);
        let dlat = 100.0 / 111_195.0;
        let dlon = dlat / lat.to_radians().cos();
        vec![
            [lon, lat],
            [lon + dlon, lat],
            [lon + dlon, lat + dlat],
            [lon, lat + dlat],
        ]
    }

    #[test]
    fn area_of_a_hectare_square() {
        let a = area_ha(&square());
        assert!((a - 1.0).abs() < 0.01, "{a}");
        let mut reversed = square();
        reversed.reverse();
        assert!((area_ha(&reversed) - a).abs() < 1e-9, "orientation-free");
    }

    #[test]
    fn validate_drops_the_closing_point_and_rejects_bad_rings() {
        let mut closed = square();
        closed.push(closed[0]);
        assert_eq!(validate(&closed).expect("valid").len(), 4);

        let sq = square();
        assert!(validate(&sq[..2]).is_err(), "too few points");
        assert!(validate(&[sq[0], sq[1], sq[1]]).is_err(), "no area");
        let swapped: Vec<Point> = sq.iter().map(|[lon, lat]| [*lat, *lon]).collect();
        assert!(
            validate(&swapped).is_err(),
            "latitude 104.92 is out of range"
        );
        assert!(
            validate(&[[200.0, 0.0], [0.0, 1.0], [1.0, 1.0]]).is_err(),
            "out of range"
        );
        assert!(
            validate(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]]).is_err(),
            "far too big"
        );
        assert!(validate(&[[f64::NAN, 0.0], [0.0, 1.0], [1.0, 1.0]]).is_err());
    }

    #[test]
    fn grid_cells_round_down_on_both_hemispheres() {
        assert_eq!(grid_cell(11.56, 104.92), "115:1049");
        assert_eq!(grid_cell(-0.05, -0.05), "-1:-1");
        let (lat, lon) = centroid(&square());
        assert_eq!(grid_cell(lat, lon), "115:1049");
    }
}
