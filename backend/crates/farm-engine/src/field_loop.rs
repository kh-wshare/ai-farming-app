//! One long-lived async task per field (tech spec §3.4, FR-06, FR-07).
//!
//! observe → recall → decide → guard → act → remember, then sleep until the next wake event
//! or the 15-minute timer. Bursts of wake events are coalesced into one iteration. The loop keeps
//! its recent readings in [`Memory`], so each iteration reads only what is new.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use chrono::{DateTime, Timelike, Utc};
use farm_common::{
    Store,
    db::DecisionRecord,
    model::{ForecastHour, Proposal, WakeReason},
};
use farm_models::{Decide, DecisionInput};
use farm_notify::Notifier;
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

use crate::{
    memory::Memory,
    safety::{Guard, Verdict},
    valve::{Command, Valves},
};

pub const TIMER: Duration = Duration::from_secs(15 * 60);
const SOIL_MOISTURE: &str = "soil_moisture";

pub struct Ctx {
    pub store: Store,
    pub model: Box<dyn Decide>,
    pub guard: Guard,
    pub notifier: Arc<dyn Notifier>,
    /// Caps in-flight DB work per worker so a slow cluster causes back-pressure, not a pile-up.
    pub db_permits: Semaphore,
    /// Sends watering commands to valves; `None` means advice only.
    pub valves: Option<Arc<Valves>>,
}

/// Why a loop wakes, and when the event was sent.
#[derive(Debug, Clone, Copy)]
pub struct Wake {
    pub reason: WakeReason,
    pub at: DateTime<Utc>,
}

pub async fn run(field_id: Uuid, mut wake: mpsc::Receiver<Wake>, ctx: Arc<Ctx>) {
    let mut timer = tokio::time::interval(TIMER);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut memory = Memory::default();
    tracing::debug!(%field_id, "loop started");

    loop {
        let first = tokio::select! {
            msg = wake.recv() => match msg {
                Some(w) => w,
                None => break, // channel closed: field handed to another worker
            },
            _ = timer.tick() => Wake { reason: WakeReason::Timer, at: Utc::now() },
        };
        // Coalesce: one iteration answers every wake that queued meanwhile.
        let mut batch = vec![first];
        while let Ok(w) = wake.try_recv() {
            batch.push(w);
        }
        let reason = coalesced_reason(&batch);
        let data_since = batch
            .iter()
            .filter(|w| w.reason == WakeReason::Data)
            .map(|w| w.at)
            .min();

        let started = Instant::now();
        match iterate(field_id, reason, &mut memory, &ctx).await {
            Ok(()) => {
                metrics::counter!("loop_iterations_total").increment(1);
                // NFR-02: reading arrived (ingest's wake) → decision written.
                if let Some(at) = data_since {
                    let secs = (Utc::now() - at).num_milliseconds().max(0) as f64 / 1000.0;
                    metrics::histogram!("reading_to_decision_seconds").record(secs);
                }
            }
            Err(e) => {
                tracing::warn!(%field_id, error = %format!("{e:#}"), "loop iteration failed");
                metrics::counter!("loop_errors_total").increment(1);
            }
        }
        metrics::histogram!("loop_iteration_seconds").record(started.elapsed().as_secs_f64());
    }
    tracing::debug!(%field_id, "loop stopped");
}

/// Feedback wins: it must always produce a decision. Otherwise the first reason.
fn coalesced_reason(batch: &[Wake]) -> WakeReason {
    if batch.iter().any(|w| w.reason == WakeReason::Feedback) {
        WakeReason::Feedback
    } else {
        batch.first().map_or(WakeReason::Timer, |w| w.reason)
    }
}

/// The forecast from the current hour on.
fn upcoming(hours: Vec<ForecastHour>, now: DateTime<Utc>) -> Vec<ForecastHour> {
    let hour = now
        .with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(now);
    hours.into_iter().filter(|h| h.hour >= hour).collect()
}

async fn iterate(field_id: Uuid, reason: WakeReason, memory: &mut Memory, ctx: &Ctx) -> Result<()> {
    let _permit = ctx.db_permits.acquire().await?;
    let store = &ctx.store;
    let now = Utc::now();

    // Observe.
    let (state, water_used_today) = tokio::try_join!(
        store.field_state(field_id),
        store.water_used(field_id, now.date_naive()),
    )?;
    let Some(mut state) = state else {
        tracing::warn!(%field_id, "no field_state row; skipping");
        return Ok(());
    };
    if memory.needs_layout(now) {
        let area = async {
            match state.farm_id {
                Some(farm_id) => store.field_area(farm_id, field_id).await,
                None => Ok(None),
            }
        };
        let (devices, area) = tokio::try_join!(store.field_devices(field_id), area)?;
        let of_kind = |k: &str| {
            devices
                .iter()
                .filter(|(_, kind)| kind == k)
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
        };
        let valve = of_kind("valve").into_iter().min();
        memory.set_layout(of_kind("soil"), valve, area, now);
    }

    // Recall: new readings per device (Q4) and the cell's forecast (Q5), concurrently.
    let reads = memory.devices().iter().flat_map(|&device| {
        let since = memory.since(device, now);
        Memory::days(since, now)
            .into_iter()
            .map(move |day| async move {
                store
                    .readings_since(device, day, since)
                    .await
                    .map(|rows| (device, rows))
            })
    });
    let forecast = async {
        if state.grid_cell.is_empty() {
            return Ok(None);
        }
        store.forecast(&state.grid_cell).await
    };
    let (readings, forecast) = tokio::try_join!(futures::future::try_join_all(reads), forecast)?;
    for (device, rows) in readings {
        for (ts, metric, value) in rows {
            memory.mark_seen(device, ts);
            if metric == SOIL_MOISTURE {
                memory.add(device, ts, value);
            }
        }
    }
    memory.trim(now);
    let forecast = forecast.map_or_else(Vec::new, |(_, hours)| upcoming(hours, now));

    // The newest reading becomes the field's observed state (Q6).
    let observed = memory
        .latest()
        .filter(|(ts, _)| state.last_reading_at.is_none_or(|t| *ts > t));
    if let Some((ts, value)) = observed {
        state.soil_moisture = Some(value);
        state.last_reading_at = Some(ts);
    }
    // Fields without sensors (manual or seeded moisture) fall back to the state row.
    let mut moisture_recent = memory.moisture_newest_first();
    if moisture_recent.is_empty() {
        moisture_recent.extend(state.soil_moisture);
    }

    // Decide.
    let proposal = ctx.model.decide(&DecisionInput {
        state: &state,
        moisture_recent: &moisture_recent,
        forecast: &forecast,
        area_ha: memory.area_ha,
    });

    // Guard.
    let verdict = ctx
        .guard
        .check(&state, &forecast, &proposal, water_used_today, now);
    // A command needs somewhere to go: a valve on the field and the farm in its topic.
    let target = match (&ctx.valves, state.farm_id, memory.valve()) {
        (Some(valves), Some(farm_id), Some(device_id)) => Some((valves, farm_id, device_id)),
        _ => None,
    };
    let verdict = match verdict {
        Verdict::Automate if target.is_none() => Verdict::AdviseOnly { why: "no_valve" },
        v => v,
    };

    let write_observed = async {
        match observed {
            Some((ts, value)) => store.update_field_observed(field_id, value, ts).await,
            None => Ok(()),
        }
    };

    // Only a change becomes a decision; everything else is just counted (tech spec §3.5).
    let changed = state.last_decision.as_deref() != Some(proposal.kind());
    if !changed && reason != WakeReason::Feedback {
        tokio::try_join!(store.count_evaluation(field_id, now), write_observed)?;
        return Ok(());
    }

    // Remember, then act: the command carries the decision's id.
    let automate = verdict == Verdict::Automate;
    let (title, reason_text) = match &proposal {
        Proposal::Irrigate { litres, reason, .. } if automate => (
            format!("Watering automatically: {litres:.0} L"),
            reason.clone(),
        ),
        Proposal::Irrigate { litres, reason, .. } => {
            (format!("Water now: {litres:.0} L"), reason.clone())
        }
        Proposal::Wait { reason, .. } => ("No watering needed".to_owned(), reason.clone()),
    };
    let inputs = serde_json::json!({
        "wake": format!("{reason:?}"),
        "moisture_recent": moisture_recent.iter().take(8).collect::<Vec<_>>(),
        "rain_12h_mm": forecast.iter().take(12).map(|h| h.rain_mm).sum::<f32>(),
        "water_used_today": water_used_today,
        "area_ha": memory.area_ha,
    });
    let record = DecisionRecord {
        field_id,
        farmer_id: state.farmer_id,
        kind: proposal.kind(),
        inputs_json: inputs.to_string(),
        output_json: serde_json::to_string(&proposal)?,
        confidence: proposal.confidence(),
        model_version: ctx.model.version(),
        guard_result: verdict.label(),
        title: title.clone(),
        reason: reason_text.clone(),
        soil_moisture: state.soil_moisture,
    };
    let (decision_id, ()) = tokio::try_join!(store.record_decision(&record, now), write_observed)?;

    if automate
        && let (Some((valves, farm_id, device_id)), Proposal::Irrigate { litres, .. }) =
            (target, &proposal)
    {
        valves
            .send(Command {
                cmd_id: decision_id,
                field_id,
                farm_id,
                device_id,
                farmer_id: state.farmer_id,
                litres: *litres,
            })
            .await?;
    }

    if let Some(farmer_id) = state.farmer_id {
        ctx.notifier.send(farmer_id, &title, &reason_text).await?;
    }
    tracing::info!(%field_id, %decision_id, kind = proposal.kind(), verdict = verdict.label(), "decision recorded");
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    fn wake(reason: WakeReason) -> Wake {
        Wake {
            reason,
            at: Utc::now(),
        }
    }

    #[test]
    fn feedback_wins_when_wakes_are_coalesced() {
        let batch = [
            wake(WakeReason::Data),
            wake(WakeReason::Feedback),
            wake(WakeReason::Data),
        ];
        assert_eq!(coalesced_reason(&batch), WakeReason::Feedback);
        assert_eq!(
            coalesced_reason(&[wake(WakeReason::Weather), wake(WakeReason::Data)]),
            WakeReason::Weather
        );
    }

    #[test]
    fn past_forecast_hours_are_dropped() {
        let now = Utc::now();
        let hours = (-3..3)
            .map(|i| ForecastHour {
                hour: now + Duration::hours(i),
                rain_mm: i as f32,
                temp_c: 30.0,
                humidity: 70.0,
                wind_kmh: 5.0,
            })
            .collect();
        let up = upcoming(hours, now);
        assert_eq!(up.len(), 3, "the current hour and two after it");
        assert!(up.iter().all(|h| h.rain_mm >= 0.0));
    }

    /// A field seeded in a live ScyllaDB: 2 ha of rice, a soil sensor with dry readings, an
    /// optional valve and a dry 48 h forecast.
    struct Seeded {
        store: Store,
        field_id: Uuid,
        farmer_id: Uuid,
        sensor: Uuid,
        now: DateTime<Utc>,
    }

    impl Seeded {
        async fn new(
            cfg: &farm_common::Config,
            automation: bool,
            valve: Option<Uuid>,
            readings: &[(i64, f32)],
        ) -> Self {
            use farm_common::grid::cell_for;

            let store = Store::connect(cfg).await.expect("connect");
            let db = store.session().clone();
            let (field_id, farm_id, farmer_id, sensor) = (
                Uuid::new_v4(),
                Uuid::new_v4(),
                Uuid::new_v4(),
                Uuid::new_v4(),
            );
            let n = field_id.as_u128();
            let cell = cell_for(
                ((n % 1600) as f64 - 800.0) / 10.0 + 0.05,
                (((n >> 16) % 3600) as f64 - 1800.0) / 10.0 + 0.05,
            );
            db.query_unpaged(
                "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, \
                 automation_enabled, auto_threshold, max_litres_day, thresholds) \
                 VALUES (?, ?, ?, 'rice', 'tillering', ?, ?, 0.85, 4000, {'moisture_low': 25.0})",
                (field_id, farm_id, farmer_id, cell.as_str(), automation),
            )
            .await
            .expect("field_state");
            db.query_unpaged(
                "INSERT INTO fields_by_farm (farm_id, field_id, name, crop, area_ha) VALUES (?, ?, 'Test', 'rice', 2.0)",
                (farm_id, field_id),
            )
            .await
            .expect("fields_by_farm");
            let devices = std::iter::once((sensor, "soil")).chain(valve.map(|v| (v, "valve")));
            for (device, kind) in devices {
                db.query_unpaged(
                    "INSERT INTO devices_by_field (field_id, device_id, kind) VALUES (?, ?, ?)",
                    (field_id, device, kind),
                )
                .await
                .expect("devices_by_field");
            }
            let start = Utc::now()
                .with_minute(0)
                .and_then(|t| t.with_second(0))
                .and_then(|t| t.with_nanosecond(0))
                .expect("hour");
            let dry: Vec<ForecastHour> = (0..48)
                .map(|i| ForecastHour {
                    hour: start + chrono::Duration::hours(i),
                    rain_mm: 0.0,
                    temp_c: 31.0,
                    humidity: 60.0,
                    wind_kmh: 6.0,
                })
                .collect();
            let now = Utc::now();
            store
                .write_forecast(&cell, now, &dry)
                .await
                .expect("forecast");
            let seeded = Self {
                store,
                field_id,
                farmer_id,
                sensor,
                now,
            };
            for &(mins, v) in readings {
                seeded.reading(mins, v).await;
            }
            seeded
        }

        /// A soil reading `mins` minutes before the seeding time.
        async fn reading(&self, mins: i64, v: f32) {
            self.store
                .insert_reading(
                    self.sensor,
                    self.now - chrono::Duration::minutes(mins),
                    &std::collections::HashMap::from([
                        ("soil_moisture".to_owned(), v),
                        ("soil_temp".to_owned(), 27.0),
                    ]),
                    Some(3.7),
                )
                .await
                .expect("reading");
        }

        fn ctx(&self, valves: Option<Arc<Valves>>) -> Ctx {
            Ctx {
                store: self.store.clone(),
                model: Box::new(farm_models::IrrigationBaseline::default()),
                guard: Guard::default(),
                notifier: Arc::new(farm_notify::LogNotifier),
                db_permits: Semaphore::new(4),
                valves,
            }
        }
    }

    fn test_config(mqtt: bool) -> farm_common::Config {
        farm_common::Config::from_lookup(farm_common::Uses { mqtt, nats: false }, |key| match key {
            "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
            _ => std::env::var(key).ok(),
        })
        .expect("config")
    }

    /// One loop against a live ScyllaDB with the schema applied; ignored by a plain `cargo test`.
    /// Run it with `make it`.
    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn recalls_readings_and_forecast_and_writes_back() {
        // Far enough apart to land in different 15-minute buckets.
        let f = Seeded::new(&test_config(false), false, None, &[(50, 22.0), (20, 18.0)]).await;
        let Seeded {
            store,
            field_id,
            farmer_id,
            now,
            ..
        } = &f;
        let (store, field_id, farmer_id, now) = (store.clone(), *field_id, *farmer_id, *now);
        let ctx = f.ctx(None);
        let mut memory = Memory::default();

        // Dry soil, dry forecast, 2 ha: irrigate, sized by the real area.
        iterate(field_id, WakeReason::Data, &mut memory, &ctx)
            .await
            .expect("iterate");
        assert_eq!(memory.moisture_newest_first(), vec![18.0, 22.0]);
        let state = store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(state.last_decision.as_deref(), Some("irrigate"));
        assert_eq!(state.soil_moisture, Some(18.0));
        let seen = state.last_reading_at.expect("last_reading_at");
        assert!(
            (seen - (now - chrono::Duration::minutes(20)))
                .num_milliseconds()
                .abs()
                < 2,
            "{seen}"
        );
        let feed = store.feed(farmer_id, 5).await.expect("feed");
        assert_eq!(feed.len(), 1);
        assert_eq!(
            feed[0].title, "Water now: 1100 L",
            "7 points × 80 L × 2 ha, rounded to 50 L"
        );

        // Nothing new: an evaluation, not another decision.
        iterate(field_id, WakeReason::Timer, &mut memory, &ctx)
            .await
            .expect("iterate");
        assert_eq!(store.feed(farmer_id, 5).await.expect("feed").len(), 1);

        // A wet reading arrives: only it is read, and the advice changes to wait.
        f.reading(1, 30.0).await;
        iterate(field_id, WakeReason::Data, &mut memory, &ctx)
            .await
            .expect("iterate");
        let state = store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(state.last_decision.as_deref(), Some("wait"));
        assert_eq!(state.soil_moisture, Some(30.0));
        assert_eq!(memory.moisture_newest_first(), vec![30.0, 18.0, 22.0]);
        assert_eq!(store.feed(farmer_id, 5).await.expect("feed").len(), 2);
    }

    /// Automation on: a command only when the field has a valve. Needs MQTT too.
    #[tokio::test]
    #[ignore = "needs MQTT and ScyllaDB with the schema applied: run `make it`"]
    async fn automates_only_when_the_field_has_a_valve() {
        let cfg = test_config(true);
        // Three falling readings: confidence 0.92, above the 0.85 opt-in threshold.
        let falling = [(80, 25.0), (50, 22.0), (20, 18.0)];

        let f = Seeded::new(&cfg, true, None, &falling).await;
        iterate(
            f.field_id,
            WakeReason::Data,
            &mut Memory::default(),
            &f.ctx(None),
        )
        .await
        .expect("iterate");
        let feed = f.store.feed(f.farmer_id, 5).await.expect("feed");
        assert_eq!(feed[0].title, "Water now: 1100 L", "no valve: advice only");

        let valve = Uuid::new_v4();
        let f = Seeded::new(&cfg, true, Some(valve), &falling).await;
        let valves = Valves::connect(
            &cfg,
            format!("loop-test-{}", Uuid::new_v4().simple()),
            f.store.clone(),
            Arc::new(farm_notify::LogNotifier),
            crate::valve::Timing::default(),
        );
        tokio::time::timeout(std::time::Duration::from_secs(10), valves.ready())
            .await
            .expect("subscribed");
        iterate(
            f.field_id,
            WakeReason::Data,
            &mut Memory::default(),
            &f.ctx(Some(valves)),
        )
        .await
        .expect("iterate");
        let feed = f.store.feed(f.farmer_id, 5).await.expect("feed");
        assert_eq!(feed[0].title, "Watering automatically: 1100 L");
        let month = farm_common::db::month_key(Utc::now());
        let commands = f
            .store
            .commands(f.field_id, &month, 5)
            .await
            .expect("commands");
        assert_eq!(commands.len(), 1);
        assert_eq!(
            commands[0].cmd_id, feed[0].decision_id,
            "the command carries the decision id"
        );
        assert_eq!(
            (
                commands[0].device_id,
                commands[0].litres,
                commands[0].status.as_str()
            ),
            (valve, 1100.0, "sent")
        );
    }
}
