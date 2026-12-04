//! Agronomist tools (FR-15): the farms an agronomist advises, the decisions waiting for their
//! review, and overrides.
//!
//! * `GET /v1/advised-farms`: each advised farm with its name and fields.
//! * `GET /v1/review-queue?limit=50`: decisions in the advised farms' `review_by_farm` queues,
//!   newest first. The engine queues watering advice under [`REVIEW_BELOW`] confidence; farm-api
//!   queues advice a farmer rejected with a note.
//! * `POST /v1/decisions/{decision_id}/override`: approve a decision, or change it. A change
//!   replaces the advice in the farmer's feed (`action = "agronomist"`), so the farmer sees it
//!   and can answer it again. Either way the override is kept with who made it and why (audit,
//!   tech spec §10) and the decision leaves the queue.
//!
//! [`REVIEW_BELOW`]: farm_common::db::REVIEW_BELOW

use std::{sync::Arc, time::Duration};

use anyhow::Result;
use axum::{
    Json,
    extract::rejection::JsonRejection,
    extract::{Path, Query, State},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use farm_common::db::{
    FEED_REASON_MAX, FEED_TITLE_MAX, ReviewItem, clip, prepare, timeuuid_month, timeuuid_time,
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
    farms::geo,
    outbreaks::LatLon,
};

/// Longest changed advice (the feed title is cut to 60 characters; the full text is kept in the
/// override and as the feed reason) and note, in characters.
const ADVICE_MAX: usize = 300;
const NOTE_MAX: usize = 500;

#[derive(Clone)]
pub struct ReviewStore {
    session: Arc<Session>,
    q: Arc<Statements>,
}

struct Statements {
    advised: PreparedStatement,
    queue: PreparedStatement,
    delete_review: PreparedStatement,
    decision_kind: PreparedStatement,
    insert_override: PreparedStatement,
    feed_ttl: PreparedStatement,
    change_feed: PreparedStatement,
}

impl ReviewStore {
    #[rustfmt::skip]
    pub async fn prepare(session: Arc<Session>, timeout: Duration) -> Result<Self> {
        let s = &session;
        let t = timeout;
        let qr = Consistency::LocalQuorum;
        let q = Statements {
            advised: prepare(s, t, Consistency::LocalOne, true,
                "SELECT farm_id FROM advised_farms WHERE agronomist_id = ?").await?,
            queue: prepare(s, t, qr, true,
                "SELECT decision_id, field_id, farmer_id, why, note, title, reason, confidence \
                 FROM review_by_farm WHERE farm_id = ? LIMIT ?").await?,
            delete_review: prepare(s, t, qr, true,
                "DELETE FROM review_by_farm WHERE farm_id = ? AND decision_id = ?").await?,
            decision_kind: prepare(s, t, qr, true,
                "SELECT kind FROM decision_log WHERE field_id = ? AND month = ? AND decision_id = ?").await?,
            insert_override: prepare(s, t, qr, true,
                "INSERT INTO decision_overrides (field_id, decision_id, agronomist_id, action, advice, \
                 note, at) VALUES (?, ?, ?, ?, ?, ?, ?)").await?,
            feed_ttl: prepare(s, t, qr, true,
                "SELECT TTL(title) FROM feed_by_farmer WHERE farmer_id = ? AND created_at = ?").await?,
            change_feed: prepare(s, t, qr, true,
                "UPDATE feed_by_farmer USING TTL ? SET title = ?, reason = ?, action = 'agronomist', \
                 litres = null, status = 'new' WHERE farmer_id = ? AND created_at = ?").await?,
        };
        Ok(Self {
            session,
            q: Arc::new(q),
        })
    }

    /// The farms `agronomist_id` advises.
    pub async fn advised(&self, agronomist_id: Uuid) -> Result<Vec<Uuid>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.advised, (agronomist_id,))
            .await?
            .into_rows_result()?;
        Ok(rows
            .rows::<(Uuid,)>()?
            .map(|r| r.map(|(id,)| id))
            .collect::<Result<_, _>>()?)
    }

    /// A farm's queue, newest first.
    pub async fn queue(&self, farm_id: Uuid, limit: i32) -> Result<Vec<ReviewItem>> {
        type Row = (
            CqlTimeuuid,
            Option<Uuid>,
            Option<Uuid>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<f32>,
        );
        let rows = self
            .session
            .execute_unpaged(&self.q.queue, (farm_id, limit))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<Row>()? {
            let (id, field_id, farmer_id, why, note, title, reason, confidence) = r?;
            let Some(field_id) = field_id else { continue };
            out.push(ReviewItem {
                farm_id,
                decision_id: id.into(),
                field_id,
                farmer_id,
                why: why.unwrap_or_default(),
                note,
                title: title.unwrap_or_default(),
                reason: reason.unwrap_or_default(),
                confidence: confidence.unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// Whether the field's decision log has `decision_id`.
    async fn decision_exists(&self, field_id: Uuid, decision_id: Uuid) -> Result<bool> {
        let Some(month) = timeuuid_month(decision_id) else {
            return Ok(false);
        };
        let rows = self
            .session
            .execute_unpaged(
                &self.q.decision_kind,
                (field_id, month.as_str(), CqlTimeuuid::from(decision_id)),
            )
            .await?
            .into_rows_result()?;
        Ok(rows.maybe_first_row::<(Option<String>,)>()?.is_some())
    }

    /// Records the override, takes the decision out of its farm's queue, and for a change puts
    /// the new advice in the farmer's feed (when the feed item has not expired).
    async fn apply(&self, o: &Override<'_>) -> Result<()> {
        let tid = CqlTimeuuid::from(o.decision_id);
        let record = self.session.execute_unpaged(
            &self.q.insert_override,
            (
                o.field_id,
                tid,
                o.agronomist_id,
                o.action.as_str(),
                o.advice,
                o.note,
                o.at,
            ),
        );
        let dequeue = async {
            if let Some(farm_id) = o.farm_id {
                self.session
                    .execute_unpaged(&self.q.delete_review, (farm_id, tid))
                    .await?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let feed = async {
            let (Some(advice), Some(farmer_id)) = (o.advice, o.farmer_id) else {
                return Ok(());
            };
            let rows = self
                .session
                .execute_unpaged(&self.q.feed_ttl, (farmer_id, tid))
                .await?
                .into_rows_result()?;
            // The row's remaining TTL, so the change does not outlive the rest of it.
            let Some((Some(ttl),)) = rows.maybe_first_row::<(Option<i32>,)>()? else {
                return Ok(());
            };
            let reason = o.note.unwrap_or("Your agronomist changed this advice.");
            self.session
                .execute_unpaged(
                    &self.q.change_feed,
                    (
                        ttl,
                        clip(advice, FEED_TITLE_MAX).as_ref(),
                        clip(reason, FEED_REASON_MAX).as_ref(),
                        farmer_id,
                        tid,
                    ),
                )
                .await?;
            Ok::<_, anyhow::Error>(())
        };
        tokio::try_join!(
            async { record.await.map_err(anyhow::Error::from) },
            dequeue,
            feed
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverrideAction {
    Approve,
    Change,
}

impl OverrideAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Change => "change",
        }
    }
}

struct Override<'a> {
    field_id: Uuid,
    decision_id: Uuid,
    farm_id: Option<Uuid>,
    farmer_id: Option<Uuid>,
    agronomist_id: Uuid,
    action: OverrideAction,
    advice: Option<&'a str>,
    note: Option<&'a str>,
    at: DateTime<Utc>,
}

// ---- Routes ----

#[derive(Serialize)]
pub struct AdvisedField {
    pub field_id: Uuid,
    pub name: String,
    pub crop: String,
    /// The middle of the field's boundary; `None` without one.
    pub location: Option<LatLon>,
}

#[derive(Serialize)]
pub struct AdvisedFarm {
    pub farm_id: Uuid,
    /// The owner's name for the farm; empty when the farm has no fields yet (the name is found
    /// through a field's owner).
    pub name: String,
    pub fields: Vec<AdvisedField>,
}

/// The agronomist's farms with names and fields. The farm's name is under its owner
/// (`farms_by_owner`), found through the owner of its first field.
pub async fn advised_farms(app: &AppState, agronomist_id: Uuid) -> Result<Vec<AdvisedFarm>> {
    let ids = app.review.advised(agronomist_id).await?;
    let farms = ids.into_iter().map(|farm_id| async move {
        let fields = app.farms.fields(farm_id).await?;
        let owner = match fields.first() {
            Some(f) => app
                .store
                .field_state(f.field_id)
                .await?
                .and_then(|s| s.farmer_id),
            None => None,
        };
        let name = match owner {
            Some(owner) => app.farms.farm(owner, farm_id).await?.map(|f| f.name),
            None => None,
        };
        Ok::<_, anyhow::Error>(AdvisedFarm {
            farm_id,
            name: name.unwrap_or_default(),
            fields: fields
                .into_iter()
                .map(|f| AdvisedField {
                    location: (!f.boundary.is_empty())
                        .then(|| LatLon::new(geo::centroid(&f.boundary))),
                    field_id: f.field_id,
                    name: f.name,
                    crop: f.crop,
                })
                .collect(),
        })
    });
    let mut farms = try_join_all(farms).await?;
    farms.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(farms)
}

#[derive(Serialize)]
pub struct Items<T> {
    items: Vec<T>,
}

pub async fn list_farms(
    State(app): State<AppState>,
    user: AuthUser,
) -> Result<Json<Items<AdvisedFarm>>, ApiError> {
    user.require(&[Role::Agronomist])?;
    Ok(Json(Items {
        items: advised_farms(&app, user.user_id).await?,
    }))
}

#[derive(Deserialize)]
pub struct QueueQuery {
    #[serde(default = "default_limit")]
    limit: i32,
}

fn default_limit() -> i32 {
    50
}

/// A queued decision with the names the dashboard shows.
#[derive(Serialize)]
pub struct QueueItem {
    #[serde(flatten)]
    item: ReviewItem,
    queued_at: Option<DateTime<Utc>>,
    farm_name: String,
    field_name: String,
    crop: String,
}

pub async fn queue(
    State(app): State<AppState>,
    user: AuthUser,
    Query(q): Query<QueueQuery>,
) -> Result<Json<Items<QueueItem>>, ApiError> {
    user.require(&[Role::Agronomist])?;
    let limit = q.limit.clamp(1, 100);
    let farms = advised_farms(&app, user.user_id).await?;
    let queues = try_join_all(farms.iter().map(|f| app.review.queue(f.farm_id, limit))).await?;
    let mut items: Vec<QueueItem> = farms
        .iter()
        .zip(queues)
        .flat_map(|(farm, queue)| {
            queue.into_iter().map(move |item| {
                let field = farm.fields.iter().find(|f| f.field_id == item.field_id);
                QueueItem {
                    queued_at: timeuuid_time(item.decision_id),
                    farm_name: farm.name.clone(),
                    field_name: field.map(|f| f.name.clone()).unwrap_or_default(),
                    crop: field.map(|f| f.crop.clone()).unwrap_or_default(),
                    item,
                }
            })
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.queued_at));
    items.truncate(limit as usize);
    Ok(Json(Items { items }))
}

#[derive(Deserialize)]
pub struct OverrideBody {
    field_id: Uuid,
    action: OverrideAction,
    /// The new advice, for `change`.
    advice: Option<String>,
    note: Option<String>,
}

#[derive(Serialize)]
pub struct OverrideAnswer {
    decision_id: Uuid,
    action: &'static str,
}

/// `text` trimmed, `None` when empty; 422 when longer than `max` characters.
fn clean<'a>(text: Option<&'a str>, max: usize, what: &str) -> Result<Option<&'a str>, ApiError> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > max {
        return Err(invalid(format!("{what} is longer than {max} characters")));
    }
    Ok(Some(text))
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_override",
        message,
    )
}

pub async fn override_decision(
    State(app): State<AppState>,
    user: AuthUser,
    Path(decision_id): Path<Uuid>,
    body: Result<Json<OverrideBody>, JsonRejection>,
) -> Result<Json<OverrideAnswer>, ApiError> {
    user.require(&[Role::Agronomist])?;
    let Json(req) = body?;
    let advice = clean(req.advice.as_deref(), ADVICE_MAX, "advice")?;
    let note = clean(req.note.as_deref(), NOTE_MAX, "note")?;
    match (req.action, advice) {
        (OverrideAction::Change, None) => return Err(invalid("a change needs the new advice")),
        (OverrideAction::Approve, Some(_)) => {
            return Err(invalid("approve keeps the advice; send action \"change\""));
        }
        _ => {}
    }
    // Only for a field on a farm the agronomist advises, and a decision of that field.
    let state = match app.store.field_state(req.field_id).await? {
        Some(s) if app.auth.can_see_field(&user, &s).await? => s,
        _ => return Err(ApiError::not_found()),
    };
    if !app
        .review
        .decision_exists(req.field_id, decision_id)
        .await?
    {
        return Err(ApiError::not_found());
    }
    app.review
        .apply(&Override {
            field_id: req.field_id,
            decision_id,
            farm_id: state.farm_id,
            farmer_id: state.farmer_id,
            agronomist_id: user.user_id,
            action: req.action,
            advice,
            note,
            at: Utc::now(),
        })
        .await?;
    metrics::counter!("overrides_total", "action" => req.action.as_str()).increment(1);
    tracing::info!(%decision_id, field_id = %req.field_id, agronomist_id = %user.user_id, action = req.action.as_str(), "decision overridden");
    Ok(Json(OverrideAnswer {
        decision_id,
        action: req.action.as_str(),
    }))
}
