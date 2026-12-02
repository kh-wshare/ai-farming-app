//! farm-engine: owns a share of all fields and runs one decision loop per owned field.

mod field_loop;
mod safety;
mod scheduler;

use std::{collections::HashMap, env, sync::Arc};

use anyhow::{Context, Result};
use farm_common::{
    Config, Store,
    model::{WakeEvent, WakeReason},
    telemetry,
};
use farm_models::IrrigationBaseline;
use futures::StreamExt;
use tokio::sync::{Semaphore, mpsc};
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env()?;
    telemetry::init("farm-engine", cfg.metrics_addr)?;

    // Worker identity and the live worker set.
    // TODO(Phase 2): replace the static WORKERS list with heartbeats in NATS KV (tech spec §3.2).
    let me = env::var("WORKER_ID").unwrap_or_else(|_| "engine-0".into());
    let workers: Vec<String> = env::var("WORKERS")
        .unwrap_or_else(|_| me.clone())
        .split(',')
        .map(|s| s.trim().to_owned())
        .collect();

    let store = Store::connect(&cfg).await?;
    let ctx = Arc::new(field_loop::Ctx {
        store,
        model: Box::new(IrrigationBaseline::default()),
        guard: safety::Guard::default(),
        notifier: Arc::new(farm_notify::LogNotifier),
        db_permits: Semaphore::new(cfg.db_max_in_flight),
    });

    let nats = async_nats::connect(&cfg.nats_url)
        .await
        .with_context(|| format!("NATS at {}", cfg.nats_url))?;
    let mut sub = nats.subscribe("wake.>").await?;
    tracing::info!(%me, ?workers, "engine ready, listening on wake.>");

    let mut loops: HashMap<Uuid, mpsc::Sender<WakeReason>> = HashMap::new();
    while let Some(msg) = sub.next().await {
        let Ok(ev) = serde_json::from_slice::<WakeEvent>(&msg.payload) else {
            metrics::counter!("wake_invalid_total").increment(1);
            continue;
        };
        if !scheduler::is_mine(&me, ev.field_id, &workers) {
            continue;
        }
        let tx = loops.entry(ev.field_id).or_insert_with(|| {
            // Small buffer: extra wakes are coalesced, so a full buffer is harmless.
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(field_loop::run(ev.field_id, rx, ctx.clone()));
            metrics::gauge!("loops_owned").increment(1.0);
            tx
        });
        let _ = tx.try_send(ev.reason);
    }
    Ok(())
}
