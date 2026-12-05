//! A field loop's working memory between iterations (FR-07).
//!
//! The loop keeps its last 24 h of soil moisture here, one point per 15 minutes, so an iteration
//! reads only the readings newer than the last one it saw (Q4 with `ts > since`), usually one or
//! two rows, instead of a day of them. ScyllaDB stays the source of truth: a new loop (start,
//! hand-over) reads the full 24 h once.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use farm_common::db::FieldProfile;
use uuid::Uuid;

/// How far back readings count.
pub const WINDOW: Duration = Duration::hours(24);
/// One moisture point is kept per bucket: the newest reading in it.
pub const BUCKET: Duration = Duration::minutes(15);
/// How often the field's devices and details (area, soil, planting date) are read again.
pub const LAYOUT_REFRESH: Duration = Duration::hours(1);
/// How often the region's outbreaks are read without an outbreak wake.
pub const OUTBREAKS_REFRESH: Duration = Duration::hours(1);
/// Area used when a field has no details row (simulated and seeded fields).
pub const DEFAULT_AREA_HA: f32 = 1.0;

#[derive(Debug, Default)]
pub struct Memory {
    /// Soil-moisture devices on the field.
    devices: Vec<Uuid>,
    /// The valve that automated watering commands go to, if the field has one.
    valve: Option<Uuid>,
    pub area_ha: f32,
    pub soil_type: Option<String>,
    pub planting_date: Option<NaiveDate>,
    layout_at: Option<DateTime<Utc>>,
    /// Per device: the newest reading time read so far.
    seen: HashMap<Uuid, DateTime<Utc>>,
    /// Bucket start (unix seconds) → newest reading in that bucket.
    moisture: BTreeMap<i64, (DateTime<Utc>, f32)>,
    /// When the region's outbreaks were last read.
    outbreaks_at: Option<DateTime<Utc>>,
}

impl Memory {
    /// Whether the region's outbreaks should be read: hourly, as a fallback to the wake farm-api
    /// sends when one is reported.
    pub fn needs_outbreaks(&self, now: DateTime<Utc>) -> bool {
        self.outbreaks_at
            .is_none_or(|t| now - t >= OUTBREAKS_REFRESH)
    }

    pub fn outbreaks_read(&mut self, now: DateTime<Utc>) {
        self.outbreaks_at = Some(now);
    }

    /// An outbreak was reported in the region: read them on the next iteration.
    pub fn outbreaks_due(&mut self) {
        self.outbreaks_at = None;
    }

    /// Whether devices and area should be read again.
    pub fn needs_layout(&self, now: DateTime<Utc>) -> bool {
        self.layout_at.is_none_or(|t| now - t >= LAYOUT_REFRESH)
    }

    /// Sets the field's soil devices, valve and details. A device that is new to the loop is read
    /// from 24 h back; one that left is forgotten.
    pub fn set_layout(
        &mut self,
        devices: Vec<Uuid>,
        valve: Option<Uuid>,
        profile: FieldProfile,
        now: DateTime<Utc>,
    ) {
        self.seen.retain(|d, _| devices.contains(d));
        self.devices = devices;
        self.valve = valve;
        self.area_ha = profile
            .area_ha
            .filter(|a| *a > 0.0)
            .unwrap_or(DEFAULT_AREA_HA);
        self.soil_type = profile.soil_type;
        self.planting_date = profile.planting_date;
        self.layout_at = Some(now);
    }

    pub fn devices(&self) -> &[Uuid] {
        &self.devices
    }

    pub fn valve(&self) -> Option<Uuid> {
        self.valve
    }

    /// Where to resume reading a device: just after its newest reading seen, but never more than
    /// [`WINDOW`] back.
    pub fn since(&self, device: Uuid, now: DateTime<Utc>) -> DateTime<Utc> {
        let floor = now - WINDOW;
        self.seen.get(&device).map_or(floor, |t| (*t).max(floor))
    }

    /// The `sensor_readings` day partitions that may hold readings after `since`.
    pub fn days(since: DateTime<Utc>, now: DateTime<Utc>) -> Vec<NaiveDate> {
        let (mut day, last) = (since.date_naive(), now.date_naive());
        let mut out = Vec::new();
        while day <= last {
            out.push(day);
            match day.succ_opt() {
                Some(next) => day = next,
                None => break,
            }
        }
        out
    }

    /// Records a device's soil-moisture reading.
    pub fn add(&mut self, device: Uuid, ts: DateTime<Utc>, value: f32) {
        let seen = self.seen.entry(device).or_insert(ts);
        *seen = (*seen).max(ts);
        let bucket = ts.timestamp().div_euclid(BUCKET.num_seconds());
        let slot = self.moisture.entry(bucket).or_insert((ts, value));
        if ts >= slot.0 {
            *slot = (ts, value);
        }
    }

    /// Notes that a device was read up to `ts`, even if nothing new was a moisture reading.
    pub fn mark_seen(&mut self, device: Uuid, ts: DateTime<Utc>) {
        let seen = self.seen.entry(device).or_insert(ts);
        *seen = (*seen).max(ts);
    }

    /// Drops points older than [`WINDOW`].
    pub fn trim(&mut self, now: DateTime<Utc>) {
        let cutoff = now - WINDOW;
        self.moisture.retain(|_, (ts, _)| *ts >= cutoff);
    }

    /// Moisture points, newest first (the model's `moisture_recent`).
    pub fn moisture_newest_first(&self) -> Vec<f32> {
        self.moisture.values().rev().map(|(_, v)| *v).collect()
    }

    /// The newest reading: `(ts, moisture)`.
    pub fn latest(&self) -> Option<(DateTime<Utc>, f32)> {
        self.moisture.values().next_back().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, h, m, 0)
            .single()
            .expect("valid")
    }

    #[test]
    fn keeps_the_newest_reading_per_15_minutes_newest_first() {
        let (mut mem, d) = (Memory::default(), Uuid::new_v4());
        mem.add(d, at(6, 1), 30.0);
        mem.add(d, at(6, 14), 29.0); // same bucket, newer
        mem.add(d, at(6, 5), 99.0); // same bucket, older: ignored
        mem.add(d, at(6, 16), 28.0);
        assert_eq!(mem.moisture_newest_first(), vec![28.0, 29.0]);
        assert_eq!(mem.latest(), Some((at(6, 16), 28.0)));
    }

    #[test]
    fn resumes_after_the_newest_reading_but_not_beyond_a_day() {
        let (mut mem, d) = (Memory::default(), Uuid::new_v4());
        let now = at(12, 0);
        assert_eq!(mem.since(d, now), now - WINDOW, "new device: a full day");
        mem.add(d, at(11, 58), 20.0);
        assert_eq!(mem.since(d, now), at(11, 58));
        mem.mark_seen(d, at(11, 59));
        assert_eq!(mem.since(d, now), at(11, 59));
        assert_eq!(
            mem.since(d, now + Duration::days(3)),
            now + Duration::days(2)
        );
    }

    #[test]
    fn trims_old_points() {
        let (mut mem, d) = (Memory::default(), Uuid::new_v4());
        mem.add(d, at(1, 0) - Duration::days(1), 40.0);
        mem.add(d, at(6, 0), 30.0);
        mem.trim(at(6, 30));
        assert_eq!(mem.moisture_newest_first(), vec![30.0]);
    }

    #[test]
    fn day_partitions_span_midnight() {
        let now = at(0, 30);
        let days = Memory::days(now - WINDOW, now);
        assert_eq!(
            days,
            vec![now.date_naive().pred_opt().expect("day"), now.date_naive()]
        );
        assert_eq!(Memory::days(at(6, 0), at(7, 0)).len(), 1);
    }

    #[test]
    fn layout_refreshes_hourly_and_forgets_removed_devices() {
        let mut mem = Memory::default();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert!(mem.needs_layout(at(6, 0)));
        mem.set_layout(vec![a, b], None, FieldProfile::default(), at(6, 0));
        assert_eq!(mem.area_ha, DEFAULT_AREA_HA);
        assert_eq!(mem.valve(), None);
        assert!(!mem.needs_layout(at(6, 59)));
        assert!(mem.needs_layout(at(7, 0)));
        mem.add(a, at(6, 10), 25.0);
        mem.add(b, at(6, 11), 26.0);
        let v = Uuid::new_v4();
        mem.set_layout(
            vec![a],
            Some(v),
            FieldProfile {
                area_ha: Some(2.5),
                ..Default::default()
            },
            at(7, 0),
        );
        assert_eq!(mem.area_ha, 2.5);
        assert_eq!(mem.valve(), Some(v));
        assert_eq!(mem.since(b, at(7, 0)), at(7, 0) - WINDOW, "b left");
        assert_eq!(mem.since(a, at(7, 0)), at(6, 10), "a kept");
    }
}
