//! Pest and disease outbreaks by region (FR-15 map; tech spec §3.8).
//!
//! * `POST /v1/fields/{field_id}/outbreaks`: an agronomist records an outbreak they confirmed
//!   on a field they advise. Photo detection (UC-2) will write the same table.
//! * `GET /v1/outbreaks?weeks=4`: outbreaks in the regions of the agronomist's fields, newest
//!   first, for the dashboard's map.
//!
//! A report wakes the loops of every field in its region, which warn farmers growing the same
//! crop (card #30, [`farm_common::outbreak`]).
//!
//! A region is a whole-degree square ([`region_of`]). Reports from other farms are placed at
//! the middle of their field's 0.1° weather cell (about 11 km) and carry no field, farm or note,
//! so a map does not reveal where another farmer's field is.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use anyhow::Result;
use axum::{
    Json,
    extract::rejection::JsonRejection,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use farm_common::{
    Store,
    db::{new_timeuuid, prepare, timeuuid_time},
    grid::{cell_center, cell_for, region_cells, region_of},
    model::{WakeEvent, WakeReason, wake_shard},
    outbreak::{iso_week, recent_weeks},
};
use futures::future::try_join_all;
use scylla::{
    client::session::Session,
    statement::{Consistency, prepared::PreparedStatement},
    value::CqlTimeuuid,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{AuthUser, Role},
    error::ApiError,
    review::{AdvisedFarm, advised_farms},
};

const PEST_MAX: usize = 80;
const NOTE_MAX: usize = 500;
/// Reports read per region and week; an outbreak map does not need more.
const PER_WEEK: i32 = 200;
/// The longest history the map asks for. The table keeps 90 days.
const MAX_WEEKS: u32 = 12;

/// A point on the map, in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    pub fn new((lat, lon): (f64, f64)) -> Self {
        Self { lat, lon }
    }
}

/// One row of `outbreaks_by_region`.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub region_id: String,
    pub week: String,
    pub reported_at: Uuid,
    pub field_id: Option<Uuid>,
    pub pest: String,
    /// The field's crop: only farmers growing it are warned.
    pub crop: String,
    pub confidence: f32,
    pub grid_cell: String,
    pub source: String,
    pub note: Option<String>,
}

#[derive(Clone)]
pub struct OutbreakStore {
    session: Arc<Session>,
    q: Arc<Statements>,
}

struct Statements {
    insert: PreparedStatement,
    list: PreparedStatement,
}

impl OutbreakStore {
    #[rustfmt::skip]
    pub async fn prepare(session: Arc<Session>, timeout: Duration) -> Result<Self> {
        let s = &session;
        let t = timeout;
        let q = Statements {
            insert: prepare(s, t, Consistency::LocalQuorum, true,
                "INSERT INTO outbreaks_by_region (region_id, week, reported_at, field_id, pest, \
                 crop, confidence, grid_cell, source, reported_by, note) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)").await?,
            list: prepare(s, t, Consistency::LocalOne, true,
                "SELECT reported_at, field_id, pest, crop, confidence, grid_cell, source, note \
                 FROM outbreaks_by_region WHERE region_id = ? AND week = ? LIMIT ?").await?,
        };
        Ok(Self { session, q: Arc::new(q) })
    }

    pub async fn record(&self, r: &Report, reported_by: Uuid) -> Result<()> {
        self.session
            .execute_unpaged(
                &self.q.insert,
                (
                    r.region_id.as_str(),
                    r.week.as_str(),
                    CqlTimeuuid::from(r.reported_at),
                    r.field_id,
                    r.pest.as_str(),
                    r.crop.as_str(),
                    r.confidence,
                    r.grid_cell.as_str(),
                    r.source.as_str(),
                    reported_by,
                    r.note.as_deref(),
                ),
            )
            .await?;
        Ok(())
    }

    /// A region's reports in one week, newest first.
    pub async fn week(&self, region_id: &str, week: &str) -> Result<Vec<Report>> {
        type Row = (
            CqlTimeuuid,
            Option<Uuid>,
            Option<String>,
            Option<String>,
            Option<f32>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let rows = self
            .session
            .execute_unpaged(&self.q.list, (region_id, week, PER_WEEK))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<Row>()? {
            let (id, field_id, pest, crop, confidence, grid_cell, source, note) = r?;
            out.push(Report {
                region_id: region_id.to_owned(),
                week: week.to_owned(),
                reported_at: id.into(),
                field_id,
                pest: pest.unwrap_or_default(),
                crop: crop.unwrap_or_default(),
                confidence: confidence.unwrap_or_default(),
                grid_cell: grid_cell.unwrap_or_default(),
                source: source.unwrap_or_default(),
                note,
            });
        }
        Ok(out)
    }
}

// ---- Routes ----

/// An outbreak as the map shows it.
#[derive(Debug, Serialize)]
pub struct Outbreak {
    region_id: String,
    week: String,
    reported_at: Option<DateTime<Utc>>,
    pest: String,
    /// Empty on reports from before V015.
    crop: String,
    /// 0–1; 1 when an agronomist confirmed it.
    confidence: f32,
    source: String,
    /// The field's middle on the agronomist's own farms; elsewhere the middle of its weather
    /// cell. `None` when the report has no usable cell.
    location: Option<LatLon>,
    /// Whether the field is on a farm the agronomist advises. Only then are the field, the farm
    /// and the note included.
    advised: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    field_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    farm_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

fn present(r: Report, farms: &[AdvisedFarm]) -> Outbreak {
    let own = r.field_id.and_then(|id| {
        farms.iter().find_map(|farm| {
            farm.fields
                .iter()
                .find(|f| f.field_id == id)
                .map(|f| (farm, f))
        })
    });
    let cell = cell_center(&r.grid_cell).map(LatLon::new);
    let mut out = Outbreak {
        reported_at: timeuuid_time(r.reported_at),
        region_id: r.region_id,
        week: r.week,
        pest: r.pest,
        crop: r.crop,
        confidence: r.confidence,
        source: r.source,
        location: cell,
        advised: own.is_some(),
        field_id: None,
        farm_name: None,
        field_name: None,
        note: None,
    };
    if let Some((farm, field)) = own {
        out.location = field.location.or(cell);
        out.field_id = Some(field.field_id);
        out.farm_name = Some(farm.name.clone());
        out.field_name = Some(field.name.clone());
        out.note = r.note;
    }
    out
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default = "default_weeks")]
    weeks: u32,
}

fn default_weeks() -> u32 {
    4
}

#[derive(Serialize)]
pub struct OutbreakList {
    items: Vec<Outbreak>,
    /// The regions read: those of the agronomist's fields.
    regions: Vec<String>,
}

pub async fn list(
    State(app): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<OutbreakList>, ApiError> {
    user.require(&[Role::Agronomist])?;
    let weeks = q.weeks.clamp(1, MAX_WEEKS);
    let farms = advised_farms(&app, user.user_id).await?;
    let regions: BTreeSet<String> = farms
        .iter()
        .flat_map(|f| &f.fields)
        .filter_map(|f| f.location)
        .filter_map(|p| region_of(&cell_for(p.lat, p.lon)))
        .collect();
    let keys = recent_weeks(Utc::now().date_naive(), weeks);
    let store = &app.outbreaks;
    let reads = regions
        .iter()
        .flat_map(|r| keys.iter().map(move |w| store.week(r, w)));
    let mut items: Vec<Outbreak> = try_join_all(reads)
        .await?
        .into_iter()
        .flatten()
        .map(|r| present(r, &farms))
        .collect();
    items.sort_by_key(|o| std::cmp::Reverse(o.reported_at));
    Ok(Json(OutbreakList {
        items,
        regions: regions.into_iter().collect(),
    }))
}

#[derive(Deserialize)]
pub struct ReportBody {
    /// What was found, e.g. "Brown planthopper".
    pest: String,
    note: Option<String>,
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_outbreak",
        message,
    )
}

pub async fn report(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
    body: Result<Json<ReportBody>, JsonRejection>,
) -> Result<(StatusCode, Json<Outbreak>), ApiError> {
    user.require(&[Role::Agronomist])?;
    let Json(req) = body?;
    let pest = req.pest.trim();
    if pest.is_empty() || pest.chars().count() > PEST_MAX {
        return Err(invalid(format!("pest needs 1 to {PEST_MAX} characters")));
    }
    let note = req.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > NOTE_MAX) {
        return Err(invalid(format!(
            "note is longer than {NOTE_MAX} characters"
        )));
    }
    let state = match app.store.field_state(field_id).await? {
        Some(s) if app.auth.can_see_field(&user, &s).await? => s,
        _ => return Err(ApiError::not_found()),
    };
    let Some(region_id) = region_of(&state.grid_cell) else {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "no_location",
            "This field has no location: draw its boundary first",
        ));
    };
    let reported_at = new_timeuuid();
    let day = timeuuid_time(reported_at)
        .unwrap_or_else(Utc::now)
        .date_naive();
    let r = Report {
        region_id,
        week: iso_week(day),
        reported_at,
        field_id: Some(field_id),
        pest: pest.to_owned(),
        crop: state.crop.clone(),
        confidence: 1.0,
        grid_cell: state.grid_cell.clone(),
        source: "agronomist".into(),
        note: note.map(str::to_owned),
    };
    app.outbreaks.record(&r, user.user_id).await?;
    metrics::counter!("outbreaks_reported_total", "source" => "agronomist").increment(1);
    tracing::info!(%field_id, region = %r.region_id, agronomist_id = %user.user_id, "outbreak reported");
    if let Some(nats) = app.nats.clone() {
        // Their loops also read the region hourly: a failed wake only delays the warnings.
        tokio::spawn(wake_region(app.store.clone(), nats, r.region_id.clone()));
    }
    let farms = advised_farms(&app, user.user_id).await?;
    Ok((StatusCode::CREATED, Json(present(r, &farms))))
}

/// Wakes the loop of every field in `region` (its 100 cells, Q13) with
/// [`WakeReason::Outbreak`], so they read the new report now rather than within the hour.
async fn wake_region(store: Store, nats: async_nats::Client, region: String) {
    let cells = region_cells(&region);
    let lists = futures::future::join_all(cells.iter().map(|c| store.fields_in_cell(c))).await;
    let now = Utc::now();
    let (mut woken, mut failed) = (0usize, 0usize);
    for list in lists {
        let fields = match list {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!(%region, error = %format!("{e:#}"), "cannot list a cell's fields");
                failed += 1;
                continue;
            }
        };
        for field_id in fields {
            let event = WakeEvent {
                field_id,
                reason: WakeReason::Outbreak,
                ts: now,
            };
            let Ok(payload) = serde_json::to_vec(&event) else {
                continue;
            };
            match nats
                .publish(format!("wake.{}", wake_shard(field_id)), payload.into())
                .await
            {
                Ok(()) => woken += 1,
                Err(e) => {
                    tracing::warn!(%field_id, error = %e, "could not wake the field's loop");
                    failed += 1;
                }
            }
        }
    }
    metrics::counter!("outbreak_wakes_total").increment(woken as u64);
    tracing::info!(%region, woken, failed, "woke the region's loops for an outbreak");
}
