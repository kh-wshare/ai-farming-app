//! farm-api: REST + JSON for the mobile app and the agronomist dashboard (tech spec §6.2).
//!
//! v0 routes: health, field state and the farmer feed. Auth (phone OTP + JWT, FR-01) and the
//! remaining routes land in Phase 1–3; see the Trello board.

use std::net::SocketAddr;

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use farm_common::{Config, Store, Uses, telemetry};
use serde::Deserialize;
use tower_http::{compression::CompressionLayer, cors::CorsLayer, trace::TraceLayer};
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env(Uses::default())?;
    telemetry::init("farm-api", cfg.metrics_addr)?;
    let store = Store::connect(&cfg).await?;

    let app = router(store);
    let addr: SocketAddr = cfg.http_addr;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "api listening");
    axum::serve(listener, app).await?;
    Ok(())
}

fn router(store: Store) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/fields/{field_id}/state", get(field_state))
        .route("/v1/feed", get(feed))
        .layer(CompressionLayer::new())
        // TODO(Phase 5): restrict origins to the dashboard's domain.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(store)
}

async fn field_state(
    State(store): State<Store>,
    Path(field_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    // TODO(FR-01): check that the caller may see this field.
    match store.field_state(field_id).await? {
        Some(s) => Ok(Json(s).into_response()),
        None => Err(ApiError::NotFound),
    }
}

#[derive(Deserialize)]
struct FeedQuery {
    // TODO(FR-01): take the farmer id from the JWT instead of the query string.
    farmer_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i32,
}

fn default_limit() -> i32 {
    20
}

async fn feed(
    State(store): State<Store>,
    Query(q): Query<FeedQuery>,
) -> Result<Response, ApiError> {
    let items = store.feed(q.farmer_id, q.limit.clamp(1, 50)).await?;
    Ok(Json(serde_json::json!({ "items": items })).into_response())
}

/// Errors as `{"error": {"code", "message"}}` (tech spec §6.2 conventions).
enum ApiError {
    NotFound,
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::Internal(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found", "Not found".to_owned()),
            ApiError::Internal(e) => {
                tracing::error!(error = %e, "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Something went wrong".to_owned(),
                )
            }
        };
        (
            status,
            Json(serde_json::json!({ "error": { "code": code, "message": message } })),
        )
            .into_response()
    }
}
