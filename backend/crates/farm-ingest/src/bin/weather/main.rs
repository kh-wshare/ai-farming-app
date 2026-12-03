//! weather: pulls hourly forecasts per grid cell from Open-Meteo, stores them in
//! `weather_by_cell`, and wakes the loops of the cell's fields when the forecast changes
//! significantly (FR-05, tech spec §2).
//!
//! Every `WEATHER_INTERVAL_SECS` (default hourly) it lists the cells that have fields
//! (`weather_cells`), asks for up to [`BATCH`] cells per API call, and for each cell compares the
//! next 24 hours against the previous forecast ([`change::wake_reason`]).
//!
//! Run one instance. A second one is harmless (writes are idempotent per pull) but doubles the
//! API calls and the wake-ups; a lease-based standby is a follow-up.

mod change;
mod open_meteo;

use std::future::Future;

use anyhow::Result;
use chrono::{DateTime, Utc};
use farm_common::{
    Config, Store, Uses, WeatherConfig,
    grid::{CELL_SHARDS, cell_center},
    messaging,
    model::{ForecastHour, WakeEvent, WakeReason, wake_shard},
    telemetry,
};
use futures::{StreamExt, TryStreamExt, stream};
use open_meteo::OpenMeteo;
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

/// Cells per Open-Meteo call: ~5,000 cells at 12 months is 100 calls an hour.
const BATCH: usize = 50;
/// Cells written and compared at once.
const PARALLEL_CELLS: usize = 16;

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env(Uses {
        nats: true,
        ..Uses::default()
    })?;
    let weather = WeatherConfig::from_env()?;
    telemetry::init("farm-weather", cfg.metrics_addr)?;
    let store = Store::connect(&cfg).await?;
    let nats = messaging::connect_nats(&cfg).await?;
    let api = OpenMeteo::new(&weather)?;
    tracing::info!(
        url = %weather.api_url,
        keyed = weather.api_key.is_some(),
        every_secs = weather.interval.as_secs(),
        "weather puller ready"
    );

    let mut tick = tokio::time::interval(weather.interval);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let started = std::time::Instant::now();
        match all_cells(&store).await {
            Ok(cells) => {
                let r = pull(&store, &api, &nats, &cells, Utc::now()).await;
                tracing::info!(
                    cells = cells.len(),
                    updated = r.updated,
                    failed = r.failed,
                    skipped = r.skipped,
                    woken = r.woken,
                    "weather pull done"
                );
            }
            Err(e) => tracing::error!(error = %format!("{e:#}"), "cannot list weather cells"),
        }
        metrics::histogram!("weather_pull_seconds").record(started.elapsed().as_secs_f64());
    }
}

/// Every cell in `weather_cells`.
async fn all_cells(store: &Store) -> Result<Vec<String>> {
    let shards = (0..CELL_SHARDS).map(|s| store.weather_cells(s));
    let lists = futures::future::try_join_all(shards).await?;
    Ok(lists.into_iter().flatten().collect())
}

/// Something that wakes a field's loop: NATS in production, a list in tests.
trait Wake: Sync {
    fn wake(&self, field_id: Uuid, at: DateTime<Utc>) -> impl Future<Output = Result<()>> + Send;
}

impl Wake for async_nats::Client {
    async fn wake(&self, field_id: Uuid, at: DateTime<Utc>) -> Result<()> {
        let event = WakeEvent {
            field_id,
            reason: WakeReason::Weather,
            ts: at,
        };
        self.publish(
            format!("wake.{}", wake_shard(field_id)),
            serde_json::to_vec(&event)?.into(),
        )
        .await?;
        Ok(())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    /// Cells with a new forecast stored.
    updated: usize,
    /// Cells whose fetch or write failed; they are tried again next pull.
    failed: usize,
    /// Ids that are not grid cells (test and simulator data).
    skipped: usize,
    /// Field loops woken.
    woken: usize,
}

/// One pull of `cells`, stamped `now`.
async fn pull(
    store: &Store,
    api: &OpenMeteo,
    waker: &impl Wake,
    cells: &[String],
    now: DateTime<Utc>,
) -> Report {
    let mut report = Report::default();
    let mut located = Vec::new();
    for cell in cells {
        match cell_center(cell) {
            Some(p) => located.push((cell.as_str(), p)),
            None => report.skipped += 1,
        }
    }
    for batch in located.chunks(BATCH) {
        let points: Vec<(f64, f64)> = batch.iter().map(|(_, p)| *p).collect();
        let forecasts = match api.fetch(&points).await {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), cells = batch.len(), "forecast fetch failed");
                report.failed += batch.len();
                continue;
            }
        };
        let results: Vec<Result<usize>> = stream::iter(batch.iter().zip(forecasts))
            .map(|((cell, _), hours)| update_cell(store, waker, cell, hours, now))
            .buffer_unordered(PARALLEL_CELLS)
            .collect()
            .await;
        for r in results {
            match r {
                Ok(woken) => {
                    report.updated += 1;
                    report.woken += woken;
                }
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "weather cell update failed");
                    report.failed += 1;
                }
            }
        }
    }
    let count = |result: &'static str, n: usize| {
        metrics::counter!("weather_cells_total", "result" => result).increment(n as u64);
    };
    count("updated", report.updated);
    count("failed", report.failed);
    count("skipped", report.skipped);
    metrics::counter!("weather_wakes_total").increment(report.woken as u64);
    report
}

/// Stores the cell's new forecast and, if it changed enough, wakes its fields. Returns how many
/// loops were woken.
async fn update_cell(
    store: &Store,
    waker: &impl Wake,
    cell: &str,
    hours: Vec<ForecastHour>,
    now: DateTime<Utc>,
) -> Result<usize> {
    anyhow::ensure!(!hours.is_empty(), "cell {cell}: forecast has no hours");
    let previous = store.forecast(cell).await?;
    store.write_forecast(cell, now, &hours).await?;
    let Some(reason) =
        change::wake_reason(previous.as_ref().map(|(_, h)| h.as_slice()), &hours, now)
    else {
        return Ok(0);
    };
    let fields = store.fields_in_cell(cell).await?;
    stream::iter(fields.iter().map(Ok::<_, anyhow::Error>))
        .try_for_each_concurrent(PARALLEL_CELLS, |f| waker.wake(*f, now))
        .await?;
    tracing::debug!(
        cell,
        reason,
        fields = fields.len(),
        "forecast changed; loops woken"
    );
    Ok(fields.len())
}

/// Pull tests against a live ScyllaDB and a local fake of the Open-Meteo API; ignored by a plain
/// `cargo test`. Run them with `make it`.
#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    };

    use axum::{Router, extract::Query, http::StatusCode, routing::get};
    use farm_common::grid::cell_for;
    use scylla::client::session_builder::SessionBuilder;
    use serde_json::{Value, json};

    use super::*;

    #[derive(Default)]
    struct Collect(Mutex<Vec<Uuid>>);

    impl Wake for Collect {
        async fn wake(&self, field_id: Uuid, _: DateTime<Utc>) -> Result<()> {
            self.0.lock().expect("lock").push(field_id);
            Ok(())
        }
    }

    /// A fake Open-Meteo: 48 hours from the current hour for every point asked for, with the
    /// rain per hour in `rain_x10` (tenths of a mm). `rain_x10 = u32::MAX` answers 500.
    async fn fake_open_meteo(rain_x10: Arc<AtomicU32>) -> String {
        let app = Router::new().route(
            "/v1/forecast",
            get(
                move |Query(q): Query<std::collections::HashMap<String, String>>| {
                    let rain_x10 = rain_x10.clone();
                    async move {
                        let r = rain_x10.load(Ordering::SeqCst);
                        if r == u32::MAX {
                            return Err((StatusCode::INTERNAL_SERVER_ERROR, "down".to_owned()));
                        }
                        let points = q.get("latitude").map_or(0, |l| l.split(',').count());
                        let start = Utc::now().timestamp() / 3600 * 3600;
                        let one = json!({ "hourly": {
                            "time": (0..48).map(|i| start + i * 3600).collect::<Vec<_>>(),
                            "precipitation": vec![f64::from(r) / 10.0; 48],
                            "temperature_2m": vec![29.0; 48],
                            "relative_humidity_2m": vec![75.0; 48],
                            "wind_speed_10m": vec![8.0; 48],
                        }});
                        let body: Value = if points == 1 {
                            one
                        } else {
                            Value::Array(vec![one; points])
                        };
                        Ok(axum::Json(body))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}/v1/forecast")
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn stores_forecasts_and_wakes_loops_only_on_change() {
        let cfg = Config::from_lookup(Uses::default(), |key| match key {
            "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
            _ => std::env::var(key).ok(),
        })
        .expect("config");
        let store = Store::connect(&cfg).await.expect("connect");
        let raw = SessionBuilder::new()
            .known_nodes(&cfg.scylla_nodes)
            .use_keyspace(&cfg.scylla_keyspace, false)
            .build()
            .await
            .expect("raw session");

        // A cell no other test uses, with two fields.
        let n = Uuid::new_v4().as_u128();
        let cell = cell_for(
            ((n % 1600) as f64 - 800.0) / 10.0 + 0.05,
            (((n >> 16) % 3600) as f64 - 1800.0) / 10.0 + 0.05,
        );
        let fields = [Uuid::new_v4(), Uuid::new_v4()];
        for f in fields {
            raw.query_unpaged(
                "INSERT INTO fields_by_cell (grid_cell, field_id) VALUES (?, ?)",
                (cell.as_str(), f),
            )
            .await
            .expect("fields_by_cell");
        }

        let rain = Arc::new(AtomicU32::new(0));
        let url = fake_open_meteo(rain.clone()).await;
        let api = OpenMeteo::new(&WeatherConfig {
            api_url: url,
            api_key: None,
            interval: std::time::Duration::from_secs(3600),
        })
        .expect("client");
        let cells = vec![cell.clone(), "cell-demo".to_owned()];

        // First forecast: stored, and both loops woken.
        let woken = Collect::default();
        let r = pull(&store, &api, &woken, &cells, Utc::now()).await;
        assert_eq!(
            r,
            Report {
                updated: 1,
                failed: 0,
                skipped: 1,
                woken: 2
            }
        );
        let mut got = woken.0.lock().expect("lock").clone();
        got.sort();
        let mut want = fields.to_vec();
        want.sort();
        assert_eq!(got, want);
        let (_, hours) = store.forecast(&cell).await.expect("read").expect("stored");
        assert_eq!(hours.len(), 48);
        assert!(
            hours.windows(2).all(|w| w[0].hour < w[1].hour),
            "oldest hour first"
        );
        assert_eq!((hours[0].temp_c, hours[0].humidity), (29.0, 75.0));

        // Same forecast an hour later: stored, nobody woken.
        let quiet = Collect::default();
        let r = pull(&store, &api, &quiet, &cells, Utc::now()).await;
        assert_eq!((r.updated, r.woken), (1, 0));

        // Rain appears: wake again.
        rain.store(5, Ordering::SeqCst); // 0.5 mm/h, 12 mm a day
        let r = pull(&store, &api, &Collect::default(), &cells, Utc::now()).await;
        assert_eq!((r.updated, r.woken), (1, 2));
        let (_, hours) = store.forecast(&cell).await.expect("read").expect("stored");
        assert_eq!(hours[0].rain_mm, 0.5, "newest forecast is read back");

        // API down: counted as failed, nothing written or woken.
        rain.store(u32::MAX, Ordering::SeqCst);
        let r = pull(&store, &api, &Collect::default(), &cells, Utc::now()).await;
        assert_eq!(
            r,
            Report {
                updated: 0,
                failed: 1,
                skipped: 1,
                woken: 0
            }
        );
    }
}
