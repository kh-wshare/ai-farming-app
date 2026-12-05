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
    db::{AlertRecord, AlertType, DecisionRecord, REVIEW_BELOW},
    grid::region_of,
    model::{FieldState, ForecastHour, Proposal, WakeReason},
    outbreak, weather,
};
use farm_models::{Decide, DecisionInput};
use farm_notify::{Kind, Notification, Notifier, Severity};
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
        if batch.iter().any(|w| w.reason == WakeReason::Outbreak) {
            memory.outbreaks_due();
        }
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

/// What becomes of a proposal.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Recorded as a decision. `ends_hold`: the field's hold on this kind is removed.
    Decide { ends_hold: bool },
    /// No change: only counted.
    Same,
    /// The farmer rejected or snoozed this kind of advice and the hold is not over: only counted.
    Held,
}

/// Only a change becomes a decision (tech spec §3.5), and a Feedback wake always does. Advice of a
/// kind the farmer rejected or snoozed is held back until the hold ends (FR-10). A snoozed one is
/// then given again even though it is no change; a rejected one only when the advice changes.
fn outcome(state: &FieldState, kind: &str, reason: WakeReason, now: DateTime<Utc>) -> Outcome {
    let hold = state.hold.as_ref().filter(|h| h.kind == kind);
    match hold {
        Some(h) if now < h.until => Outcome::Held,
        Some(h) if h.repeat => Outcome::Decide { ends_hold: true },
        _ if state.last_decision.as_deref() != Some(kind) || reason == WakeReason::Feedback => {
            Outcome::Decide {
                ends_hold: hold.is_some(),
            }
        }
        _ => Outcome::Same,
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
        let profile = async {
            match state.farm_id {
                Some(farm_id) => store.field_profile(farm_id, field_id).await,
                None => Ok(Default::default()),
            }
        };
        let (devices, profile) = tokio::try_join!(store.field_devices(field_id), profile)?;
        let of_kind = |k: &str| {
            devices
                .iter()
                .filter(|(_, kind)| kind == k)
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
        };
        let valve = of_kind("valve").into_iter().min();
        memory.set_layout(of_kind("soil"), valve, profile, now);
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
    let (forecast_at, forecast) = match forecast {
        Some((at, hours)) => (Some(at), upcoming(hours, now)),
        None => (None, Vec::new()),
    };

    // Severe weather (UC-4): told once per event, whatever the advice below does.
    warn_of_weather(&state, &forecast, reason, forecast_at, now, ctx).await?;
    // Pests reported nearby on the same crop (card #30): read after an outbreak wake, or hourly.
    if reason == WakeReason::Outbreak || memory.needs_outbreaks(now) {
        warn_of_outbreaks(&state, reason, now, ctx).await?;
        memory.outbreaks_read(now);
    }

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
    let input = DecisionInput {
        state: &state,
        moisture_recent: &moisture_recent,
        forecast: &forecast,
        area_ha: memory.area_ha,
        planting_date: memory.planting_date,
        soil_type: memory.soil_type.as_deref(),
        today: now.date_naive(),
    };
    let proposal = ctx.model.decide(&input);
    let band = input.target();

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

    // Everything that does not become a decision is just counted.
    let ends_hold = match outcome(&state, proposal.kind(), reason, now) {
        Outcome::Decide { ends_hold } => ends_hold,
        held_or_same => {
            if held_or_same == Outcome::Held {
                metrics::counter!("advice_held_total").increment(1);
            }
            tokio::try_join!(store.count_evaluation(field_id, now), write_observed)?;
            return Ok(());
        }
    };

    // Remember, then act: the command carries the decision's id.
    let automate = verdict == Verdict::Automate;
    let (action, litres) = match &proposal {
        Proposal::Irrigate { litres, .. } if automate => ("auto", Some(*litres)),
        Proposal::Irrigate { litres, .. } => ("irrigate", Some(*litres)),
        Proposal::Wait { .. } => ("wait", None),
    };
    let (title, reason_text) = match &proposal {
        Proposal::Irrigate { litres, reason, .. } if automate => (
            format!("Watering automatically: {}", litres_label(*litres)),
            reason.clone(),
        ),
        Proposal::Irrigate { litres, reason, .. } => (
            format!("Water now: {}", litres_label(*litres)),
            reason.clone(),
        ),
        Proposal::Wait { reason, .. } => ("No watering needed".to_owned(), reason.clone()),
    };
    let inputs = serde_json::json!({
        "wake": format!("{reason:?}"),
        "moisture_recent": moisture_recent.iter().take(8).collect::<Vec<_>>(),
        "rain_12h_mm": forecast.iter().take(12).map(|h| h.rain_mm).sum::<f32>(),
        "water_used_today": water_used_today,
        "area_ha": memory.area_ha,
        // The band and stage the rules aimed for: the app shows them with the advice.
        "stage": band.stage,
        "target_low": band.low,
        "target_high": band.high,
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
        action,
        litres,
        title: title.clone(),
        reason: reason_text.clone(),
        soil_moisture: state.soil_moisture,
        ends_hold,
        // Advice to water that the model is unsure of goes to the farm's agronomist (FR-15);
        // automatic watering is already done, so there is nothing to review.
        review_farm: match &proposal {
            Proposal::Irrigate { confidence, .. } if !automate && *confidence < REVIEW_BELOW => {
                state.farm_id
            }
            _ => None,
        },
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
        ctx.notifier
            .send(Notification {
                farmer_id,
                kind: Kind::Advice,
                field_id: Some(field_id),
                title,
                body: reason_text,
                severity: Severity::Normal,
            })
            .await?;
    }
    tracing::info!(%field_id, %decision_id, kind = proposal.kind(), verdict = verdict.label(), "decision recorded");
    Ok(())
}

/// Tells the farmer about severe weather in `forecast` they have not been told about: a feed
/// item and a severe notification (push and SMS, never rate-limited), remembered in
/// `field_state.weather_alerts` so each event is told once.
async fn warn_of_weather(
    state: &FieldState,
    forecast: &[ForecastHour],
    reason: WakeReason,
    forecast_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    ctx: &Ctx,
) -> Result<()> {
    let alerts = weather::severe(forecast, now);
    let new = weather::untold(&alerts, &state.weather_alerts);
    if new.is_empty() {
        return Ok(());
    }
    let advice = farm_models::weather::advise(&new, &state.crop, now);
    let record = AlertRecord {
        of: AlertType::Weather,
        field_id: state.field_id,
        farmer_id: state.farmer_id,
        inputs_json: serde_json::json!({
            "wake": format!("{reason:?}"),
            "grid_cell": state.grid_cell,
            "forecast_at": forecast_at,
            "crop": state.crop,
        })
        .to_string(),
        output_json: serde_json::json!({
            "kind": farm_common::db::WEATHER_ALERT,
            "alerts": new,
            "title": advice.title,
            "reason": advice.body,
        })
        .to_string(),
        confidence: advice.confidence,
        model_version: farm_models::weather::VERSION,
        title: advice.title.clone(),
        reason: advice.body.clone(),
        told: new
            .iter()
            .map(|a| (a.kind.as_str().to_owned(), a.ends_at))
            .collect(),
    };
    let decision_id = ctx.store.record_alert(&record, now).await?;
    if let Some(farmer_id) = state.farmer_id {
        ctx.notifier
            .send(Notification {
                farmer_id,
                kind: Kind::Weather,
                field_id: Some(state.field_id),
                title: advice.title,
                body: advice.body,
                severity: Severity::Severe,
            })
            .await?;
    }
    for a in &new {
        metrics::counter!("weather_alerts_total", "kind" => a.kind.as_str()).increment(1);
    }
    // UC-4's 60 s: from the forecast being stored to the farmer's alert handed over, on the
    // wake the weather puller sends for it.
    if let (WakeReason::Weather, Some(at)) = (reason, forecast_at) {
        let secs = (Utc::now() - at).num_milliseconds().max(0) as f64 / 1000.0;
        metrics::histogram!("weather_alert_seconds").record(secs);
    }
    let kinds: Vec<&str> = new.iter().map(|a| a.kind.as_str()).collect();
    tracing::info!(field_id = %state.field_id, %decision_id, ?kinds, "severe weather alert");
    Ok(())
}

async fn warn_of_outbreaks(
    state: &FieldState,
    reason: WakeReason,
    now: DateTime<Utc>,
    ctx: &Ctx,
) -> Result<()> {
    let Some(region) = region_of(&state.grid_cell) else {
        return Ok(());
    };
    if state.crop.trim().is_empty() {
        return Ok(());
    }
    let weeks = outbreak::recent_weeks(now.date_naive(), 2);
    let reads = weeks.iter().map(|w| ctx.store.outbreaks(&region, w));
    let reports: Vec<_> = futures::future::try_join_all(reads)
        .await?
        .into_iter()
        .flatten()
        .collect();
    let new = outbreak::warnings(
        &reports,
        state.field_id,
        &state.crop,
        &state.grid_cell,
        &state.outbreak_alerts,
        now,
    );
    if new.is_empty() {
        return Ok(());
    }
    let advice = farm_models::outbreak::advise(&new, &state.crop);
    let pests: Vec<serde_json::Value> = new
        .iter()
        .map(|w| {
            serde_json::json!({
                "pest": w.pest,
                "newest": w.newest,
                "on_this_field": w.on_this_field,
                "nearest_km": w.nearest_km,
            })
        })
        .collect();
    let record = AlertRecord {
        of: AlertType::Outbreak,
        field_id: state.field_id,
        farmer_id: state.farmer_id,
        inputs_json: serde_json::json!({
            "wake": format!("{reason:?}"),
            "grid_cell": state.grid_cell,
            "region_id": region,
            "weeks": weeks,
            "crop": state.crop,
        })
        .to_string(),
        output_json: serde_json::json!({
            "kind": farm_common::db::OUTBREAK_ALERT,
            "pests": pests,
            "title": advice.title,
            "reason": advice.body,
        })
        .to_string(),
        confidence: advice.confidence,
        model_version: farm_models::outbreak::VERSION,
        title: advice.title.clone(),
        reason: advice.body.clone(),
        told: new.iter().map(|w| (w.key.clone(), now)).collect(),
    };
    let decision_id = ctx.store.record_alert(&record, now).await?;
    if let Some(farmer_id) = state.farmer_id {
        ctx.notifier
            .send(Notification {
                farmer_id,
                kind: Kind::Outbreak,
                field_id: Some(state.field_id),
                title: advice.title,
                body: advice.body,
                severity: Severity::Normal,
            })
            .await?;
    }
    let here = if new.iter().any(|w| w.on_this_field) {
        "field"
    } else {
        "nearby"
    };
    metrics::counter!("outbreak_alerts_total", "where" => here).increment(1);
    let keys: Vec<&str> = new.iter().map(|w| w.key.as_str()).collect();
    tracing::info!(field_id = %state.field_id, %decision_id, ?keys, "outbreak alert");
    Ok(())
}

/// "850,000 L": whole litres with thousands separators, for the advice title.
fn litres_label(litres: f32) -> String {
    let digits = format!("{:.0}", litres.max(0.0));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} L")
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;

    #[test]
    fn litres_have_thousands_separators() {
        assert_eq!(litres_label(850_000.0), "850,000 L");
        assert_eq!(litres_label(1_250.0), "1,250 L");
        assert_eq!(litres_label(100.0), "100 L");
    }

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

    fn field(last_decision: Option<&str>, hold: Option<(&str, i64, bool)>) -> FieldState {
        let now = Utc::now();
        FieldState {
            field_id: Uuid::nil(),
            farm_id: None,
            farmer_id: None,
            crop: "rice".into(),
            stage: "tillering".into(),
            grid_cell: String::new(),
            soil_moisture: None,
            last_reading_at: None,
            last_decision: last_decision.map(Into::into),
            last_decision_id: None,
            hold: hold.map(|(kind, mins, repeat)| farm_common::model::Hold {
                kind: kind.into(),
                until: now + Duration::minutes(mins),
                repeat,
            }),
            automation_enabled: false,
            auto_threshold: 0.85,
            max_litres_day: 0.0,
            thresholds: Default::default(),
            weather_alerts: Default::default(),
            outbreak_alerts: Default::default(),
        }
    }

    #[test]
    fn only_a_change_or_feedback_becomes_a_decision() {
        let (now, data) = (Utc::now(), WakeReason::Data);
        let decide = Outcome::Decide { ends_hold: false };
        let s = field(Some("wait"), None);
        assert_eq!(outcome(&s, "irrigate", data, now), decide);
        assert_eq!(outcome(&s, "wait", data, now), Outcome::Same);
        assert_eq!(outcome(&s, "wait", WakeReason::Feedback, now), decide);
        assert_eq!(outcome(&field(None, None), "wait", data, now), decide);
    }

    #[test]
    fn held_advice_waits_for_the_hold_to_end() {
        let (now, data) = (Utc::now(), WakeReason::Data);
        let decide = Outcome::Decide { ends_hold: false };

        // Rejected "irrigate", hold not over: not given again, even as a change or on feedback.
        let rejected = field(Some("wait"), Some(("irrigate", 50, false)));
        assert_eq!(outcome(&rejected, "irrigate", data, now), Outcome::Held);
        assert_eq!(
            outcome(&rejected, "irrigate", WakeReason::Feedback, now),
            Outcome::Held
        );
        // Other advice is not held.
        let rejected = field(Some("irrigate"), Some(("irrigate", 50, false)));
        assert_eq!(outcome(&rejected, "wait", data, now), decide);

        // Once a rejection's hold is over, the advice comes back only as a change.
        let over = field(Some("irrigate"), Some(("irrigate", -1, false)));
        assert_eq!(outcome(&over, "irrigate", data, now), Outcome::Same);
        let over = field(Some("wait"), Some(("irrigate", -1, false)));
        assert_eq!(
            outcome(&over, "irrigate", data, now),
            Outcome::Decide { ends_hold: true }
        );

        // A snooze's advice is given again when the hold ends, though it is no change.
        let snoozed = field(Some("irrigate"), Some(("irrigate", 50, true)));
        assert_eq!(outcome(&snoozed, "irrigate", data, now), Outcome::Held);
        let snoozed = field(Some("irrigate"), Some(("irrigate", -1, true)));
        assert_eq!(
            outcome(&snoozed, "irrigate", data, now),
            Outcome::Decide { ends_hold: true }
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
                weather_code: None,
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
        farm_id: Uuid,
        farmer_id: Uuid,
        sensor: Uuid,
        cell: String,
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
                 VALUES (?, ?, ?, 'rice', 'tillering', ?, ?, 0.85, 1000000, {'moisture_low': 25.0})",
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
                    weather_code: None,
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
                farm_id,
                farmer_id,
                sensor,
                cell,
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

    /// Keeps what it is asked to send.
    #[derive(Default)]
    struct Captured(std::sync::Mutex<Vec<Notification>>);

    impl Notifier for Captured {
        fn send(&self, n: Notification) -> farm_notify::BoxFuture<'_, Result<()>> {
            self.0.lock().expect("lock").push(n);
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn severe_weather_is_told_once_and_leaves_the_advice_alone() {
        let f = Seeded::new(&test_config(false), false, None, &[(50, 22.0), (20, 18.0)]).await;
        // A thunderstorm in 5 hours with 60 mm of rain around it.
        let start = Utc::now()
            .with_minute(0)
            .and_then(|t| t.with_second(0))
            .and_then(|t| t.with_nanosecond(0))
            .expect("hour");
        let hours: Vec<ForecastHour> = (0..48)
            .map(|i| ForecastHour {
                hour: start + chrono::Duration::hours(i),
                rain_mm: if (5..10).contains(&i) { 12.0 } else { 0.0 },
                temp_c: 30.0,
                humidity: 85.0,
                wind_kmh: if i == 6 { 65.0 } else { 10.0 },
                weather_code: Some(if i == 6 { 95 } else { 3 }),
            })
            .collect();
        f.store
            .write_forecast(&f.cell, Utc::now(), &hours)
            .await
            .expect("forecast");
        let sent = Arc::new(Captured::default());
        let ctx = Ctx {
            notifier: sent.clone(),
            ..f.ctx(None)
        };
        let mut memory = Memory::default();
        iterate(f.field_id, WakeReason::Weather, &mut memory, &ctx)
            .await
            .expect("iterate");

        let weather: Vec<Notification> = sent
            .0
            .lock()
            .expect("lock")
            .iter()
            .filter(|n| n.kind == Kind::Weather)
            .cloned()
            .collect();
        assert_eq!(weather.len(), 1, "{weather:?}");
        let n = &weather[0];
        assert_eq!((n.severity, n.farmer_id), (Severity::Severe, f.farmer_id));
        assert!(n.title.starts_with("Storm and heavy rain"), "{}", n.title);
        assert!(n.body.contains("Up to 60 mm of rain"), "{}", n.body);

        let feed = f.store.feed(f.farmer_id, 5).await.expect("feed");
        let alert = feed
            .iter()
            .find(|i| i.action.as_deref() == Some("weather"))
            .expect("weather item in the feed");
        assert_eq!(alert.title, n.title);
        let state = f
            .store
            .field_state(f.field_id)
            .await
            .expect("read")
            .expect("state");
        let mut told: Vec<&str> = state.weather_alerts.keys().map(String::as_str).collect();
        told.sort_unstable();
        assert_eq!(told, ["heavy_rain", "storm"]);
        assert_ne!(
            state.last_decision.as_deref(),
            Some(farm_common::db::WEATHER_ALERT),
            "the alert is not the field's advice"
        );

        // The same storm an iteration later: nothing new to tell.
        iterate(f.field_id, WakeReason::Timer, &mut memory, &ctx)
            .await
            .expect("iterate again");
        let again = sent
            .0
            .lock()
            .expect("lock")
            .iter()
            .filter(|n| n.kind == Kind::Weather)
            .count();
        assert_eq!(again, 1);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn nearby_outbreaks_on_the_same_crop_are_told_once() {
        use farm_common::grid::{cell_center, cell_for, region_of};

        let f = Seeded::new(&test_config(false), false, None, &[(20, 30.0)]).await;
        let region = region_of(&f.cell).expect("region");
        // A cell next to the field's, inside its region.
        let (lat, lon) = cell_center(&f.cell).expect("centre");
        let next = [0.1, -0.1]
            .iter()
            .map(|d| cell_for(lat, lon + d))
            .find(|c| region_of(c).as_deref() == Some(region.as_str()))
            .expect("a neighbour in the region");
        let pest = format!("Test hopper {}", &Uuid::new_v4().to_string()[..8]);
        let week = outbreak::iso_week(Utc::now().date_naive());
        for (pest, crop) in [(pest.as_str(), "rice"), ("Fall armyworm", "maize")] {
            f.store
                .session()
                .query_unpaged(
                    "INSERT INTO outbreaks_by_region (region_id, week, reported_at, field_id, pest, \
                     crop, confidence, grid_cell) VALUES (?, ?, now(), ?, ?, ?, 1.0, ?)",
                    (region.as_str(), week.as_str(), Uuid::new_v4(), pest, crop, next.as_str()),
                )
                .await
                .expect("outbreak");
        }
        let sent = Arc::new(Captured::default());
        let ctx = Ctx {
            notifier: sent.clone(),
            ..f.ctx(None)
        };
        let outbreaks = || {
            sent.0
                .lock()
                .expect("lock")
                .iter()
                .filter(|n| n.kind == Kind::Outbreak)
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut memory = Memory::default();
        iterate(f.field_id, WakeReason::Outbreak, &mut memory, &ctx)
            .await
            .expect("iterate");

        let told = outbreaks();
        assert_eq!(told.len(), 1, "{told:?}");
        let n = &told[0];
        assert_eq!((n.severity, n.farmer_id), (Severity::Normal, f.farmer_id));
        assert!(n.title.contains(&pest), "{}", n.title);
        assert!(n.title.ends_with("reported nearby"), "{}", n.title);
        assert!(
            !n.title.contains("armyworm"),
            "maize pests are not told to rice"
        );

        let feed = f.store.feed(f.farmer_id, 5).await.expect("feed");
        assert!(
            feed.iter()
                .any(|i| i.action.as_deref() == Some("outbreak") && i.title == n.title),
            "outbreak item in the feed"
        );
        let state = f
            .store
            .field_state(f.field_id)
            .await
            .expect("read")
            .expect("state");
        assert!(state.outbreak_alerts.contains_key(&pest.to_lowercase()));

        // Woken again: the same pest is not told twice.
        iterate(f.field_id, WakeReason::Outbreak, &mut memory, &ctx)
            .await
            .expect("iterate again");
        assert_eq!(outbreaks().len(), 1);
    }

    fn test_config(mqtt: bool) -> farm_common::Config {
        farm_common::Config::from_lookup(farm_common::Uses { mqtt, nats: false }, |key| match key {
            "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
            _ => std::env::var(key).ok(),
        })
        .expect("config")
    }

    /// The farm's review queue (FR-15) as `(decision_id, why)`.
    async fn review_queue(store: &Store, farm_id: Uuid) -> Vec<(Uuid, String)> {
        store
            .session()
            .query_unpaged(
                "SELECT blobAsUuid(timeuuidAsBlob(decision_id)), why FROM review_by_farm WHERE farm_id = ?",
                (farm_id,),
            )
            .await
            .expect("review_by_farm")
            .into_rows_result()
            .expect("rows")
            .rows::<(Uuid, String)>()
            .expect("typed")
            .map(|r| r.expect("row"))
            .collect()
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn unsure_advice_goes_to_the_review_queue() {
        // One reading, 3 points under the band: confidence 0.65, under REVIEW_BELOW.
        let unsure = Seeded::new(&test_config(false), false, None, &[(20, 22.0)]).await;
        let mut memory = Memory::default();
        iterate(
            unsure.field_id,
            WakeReason::Data,
            &mut memory,
            &unsure.ctx(None),
        )
        .await
        .expect("iterate");
        let feed = unsure.store.feed(unsure.farmer_id, 5).await.expect("feed");
        assert_eq!(feed.len(), 1);
        assert!(feed[0].confidence < REVIEW_BELOW, "{}", feed[0].confidence);
        assert_eq!(
            review_queue(&unsure.store, unsure.farm_id).await,
            vec![(feed[0].decision_id, "low_confidence".to_owned())]
        );

        // Two readings and a clear deficit: sure enough, nothing to review.
        let sure = Seeded::new(&test_config(false), false, None, &[(50, 22.0), (20, 18.0)]).await;
        let mut memory = Memory::default();
        iterate(
            sure.field_id,
            WakeReason::Data,
            &mut memory,
            &sure.ctx(None),
        )
        .await
        .expect("iterate");
        assert_eq!(
            sure.store
                .feed(sure.farmer_id, 5)
                .await
                .expect("feed")
                .len(),
            1
        );
        assert_eq!(review_queue(&sure.store, sure.farm_id).await, vec![]);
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
            feed[0].title, "Water now: 850,000 L",
            "18% → 35% over rice's 200 mm tillering roots = 34 mm, / 0.8 efficiency, on 2 ha"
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

    /// Snoozed advice is held back, then given again once the snooze is over (FR-10).
    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn snoozed_advice_comes_back_when_the_hold_ends() {
        use farm_common::{
            db::{Feedback, HoldChange},
            model::Hold,
        };

        let f = Seeded::new(&test_config(false), false, None, &[(50, 22.0), (20, 18.0)]).await;
        let (store, field_id, farmer_id) = (f.store.clone(), f.field_id, f.farmer_id);
        let ctx = f.ctx(None);
        let mut memory = Memory::default();
        iterate(field_id, WakeReason::Data, &mut memory, &ctx)
            .await
            .expect("iterate");
        let feed = store.feed(farmer_id, 5).await.expect("feed");
        assert_eq!(feed.len(), 1, "irrigate");

        async fn snooze(store: &Store, farmer_id: Uuid, decision_id: Uuid, until: DateTime<Utc>) {
            let decision = store
                .answerable_decision(farmer_id, decision_id)
                .await
                .expect("read")
                .expect("the farmer's decision");
            assert_eq!(decision.kind, "irrigate");
            let answer = Feedback {
                action: "snooze",
                status: "snoozed",
                note: None,
                by: farmer_id,
                at: Utc::now(),
            };
            let hold = HoldChange::Set(Hold {
                kind: "irrigate".into(),
                until,
                repeat: true,
            });
            store
                .record_feedback(&decision, &answer, &hold)
                .await
                .expect("record_feedback");
        }
        let first = feed[0].decision_id;

        // Held: not even a Feedback wake gives it again.
        snooze(&store, farmer_id, first, Utc::now() + Duration::hours(2)).await;
        iterate(field_id, WakeReason::Feedback, &mut memory, &ctx)
            .await
            .expect("iterate");
        let feed = store.feed(farmer_id, 5).await.expect("feed");
        assert_eq!(feed.len(), 1, "held back");
        assert_eq!(feed[0].status, "snoozed");

        // The snooze is over: the same advice again, and the hold is gone.
        snooze(&store, farmer_id, first, Utc::now() - Duration::minutes(1)).await;
        iterate(field_id, WakeReason::Timer, &mut memory, &ctx)
            .await
            .expect("iterate");
        let feed = store.feed(farmer_id, 5).await.expect("feed");
        assert_eq!(feed.len(), 2, "given again");
        assert_eq!(
            (feed[0].title.as_str(), feed[0].status.as_str()),
            ("Water now: 850,000 L", "new")
        );
        let state = store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(state.hold, None);
        assert_eq!(state.last_decision_id, Some(feed[0].decision_id));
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
        assert_eq!(
            feed[0].title, "Water now: 850,000 L",
            "no valve: advice only"
        );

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
        assert_eq!(feed[0].title, "Watering automatically: 850,000 L");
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
            (valve, 850_000.0, "sent")
        );
    }
}
