//! `GET /v1/alerts` (FR-12): the notifications sent to the caller in the last week, newest
//! first, for the app's Alerts list. Advice is in the feed as well; the list adds what only went
//! out as a notification, such as a valve that did not answer.

use axum::{
    Json,
    extract::{Query, State},
};
use chrono::Utc;
use farm_common::db::Alert;
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    auth::{AuthUser, Role},
    error::ApiError,
};

#[derive(Deserialize)]
pub struct AlertsQuery {
    #[serde(default = "default_limit")]
    limit: i32,
}

fn default_limit() -> i32 {
    30
}

#[derive(Serialize)]
pub struct Alerts {
    items: Vec<Alert>,
}

pub async fn list(
    State(app): State<AppState>,
    user: AuthUser,
    Query(q): Query<AlertsQuery>,
) -> Result<Json<Alerts>, ApiError> {
    user.require(&[Role::Farmer, Role::Manager])?;
    let items = app
        .store
        .alerts(user.user_id, q.limit.clamp(1, 50), Utc::now())
        .await?;
    Ok(Json(Alerts { items }))
}
