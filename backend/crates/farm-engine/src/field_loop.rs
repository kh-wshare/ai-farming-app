//! One long-lived async task per field (tech spec §3.4).
//!
//! observe → recall → decide → guard → act → remember, then sleep until the next wake event
//! or the 15-minute timer. Bursts of wake events are coalesced into one iteration.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use chrono::Utc;
use farm_common::{
    Store,
    db::DecisionRecord,
    model::{Proposal, WakeReason},
};
use farm_models::{Decide, DecisionInput};
use farm_notify::Notifier;
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

use crate::safety::{Guard, Verdict};

pub const TIMER: Duration = Duration::from_secs(15 * 60);

pub struct Ctx {
    pub store: Store,
    pub model: Box<dyn Decide>,
    pub guard: Guard,
    pub notifier: Arc<dyn Notifier>,
    /// Caps in-flight DB work per worker so a slow cluster causes back-pressure, not a pile-up.
    pub db_permits: Semaphore,
}

pub async fn run(field_id: Uuid, mut wake: mpsc::Receiver<WakeReason>, ctx: Arc<Ctx>) {
    let mut timer = tokio::time::interval(TIMER);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tracing::debug!(%field_id, "loop started");

    loop {
        let reason = tokio::select! {
            msg = wake.recv() => match msg {
                Some(r) => r,
                None => break, // channel closed: field handed to another worker
            },
            _ = timer.tick() => WakeReason::Timer,
        };
        while wake.try_recv().is_ok() {} // coalesce

        let started = Instant::now();
        match iterate(field_id, reason, &ctx).await {
            Ok(()) => metrics::counter!("loop_iterations_total").increment(1),
            Err(e) => {
                tracing::warn!(%field_id, error = %e, "loop iteration failed");
                metrics::counter!("loop_errors_total").increment(1);
            }
        }
        metrics::histogram!("loop_iteration_seconds").record(started.elapsed().as_secs_f64());
    }
    tracing::debug!(%field_id, "loop stopped");
}

async fn iterate(field_id: Uuid, reason: WakeReason, ctx: &Ctx) -> Result<()> {
    let _permit = ctx.db_permits.acquire().await?;
    let now = Utc::now();

    // Observe + recall.
    let Some(state) = ctx.store.field_state(field_id).await? else {
        tracing::warn!(%field_id, "no field_state row; skipping");
        return Ok(());
    };
    // TODO(Phase 2): read the last 24 h from sensor_readings (Q4) and the forecast from
    // weather_by_cell (Q5) concurrently. Until then the latest moisture on the state row is used.
    let moisture_recent: Vec<f32> = state.soil_moisture.into_iter().collect();
    let forecast = Vec::new();

    // Decide.
    let proposal = ctx.model.decide(&DecisionInput {
        state: &state,
        moisture_recent: &moisture_recent,
        forecast: &forecast,
        area_ha: 1.0,
    });

    // Guard.
    let verdict = ctx.guard.check(&state, &forecast, &proposal, 0.0, now);

    // Only a change becomes a decision; everything else is just counted (tech spec §3.5).
    let changed = state.last_decision.as_deref() != Some(proposal.kind());
    if !changed && reason != WakeReason::Feedback {
        ctx.store.count_evaluation(field_id, now).await?;
        return Ok(());
    }

    // Act.
    if verdict == Verdict::Automate
        && let Proposal::Irrigate { litres, .. } = &proposal
    {
        tracing::info!(%field_id, litres, "would send valve command (device path lands in Phase 2)");
    }

    // Remember.
    let (title, reason_text) = match &proposal {
        Proposal::Irrigate { litres, reason, .. } => {
            (format!("Water now: {litres:.0} L"), reason.clone())
        }
        Proposal::Wait { reason, .. } => ("No watering needed".to_owned(), reason.clone()),
    };
    let decision_id = ctx.store.record_decision(&DecisionRecord {
        field_id,
        farmer_id: state.farmer_id,
        kind: proposal.kind(),
        inputs_json: serde_json::json!({ "moisture_recent": moisture_recent, "wake": format!("{reason:?}") }).to_string(),
        output_json: serde_json::to_string(&proposal)?,
        confidence: proposal.confidence(),
        model_version: ctx.model.version(),
        guard_result: verdict.label(),
        title: title.clone(),
        reason: reason_text.clone(),
        soil_moisture: state.soil_moisture,
    }, now).await?;

    if let Some(farmer_id) = state.farmer_id {
        ctx.notifier.send(farmer_id, &title, &reason_text).await?;
    }
    tracing::info!(%field_id, %decision_id, kind = proposal.kind(), verdict = verdict.label(), "decision recorded");
    Ok(())
}
