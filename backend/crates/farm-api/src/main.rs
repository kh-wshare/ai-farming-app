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

/// Route tests against a live ScyllaDB with the schema applied; ignored by a plain `cargo test`.
/// Run them with `make it`.
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use farm_common::db::DecisionRecord;
    use http_body_util::BodyExt;
    use scylla::client::session_builder::SessionBuilder;
    use serde_json::Value;
    use tower::ServiceExt;

    fn config() -> Config {
        Config::from_lookup(Uses::default(), |key| match key {
            "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
            _ => std::env::var(key).ok(),
        })
        .expect("test config")
    }

    async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).expect("request"))
            .await
            .expect("response");
        let status = res.status();
        let bytes = res.into_body().collect().await.expect("body").to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn serves_field_state_and_feed() {
        let cfg = config();
        let store = Store::connect(&cfg).await.expect("connect");
        let raw = SessionBuilder::new()
            .known_nodes(&cfg.scylla_nodes)
            .use_keyspace(&cfg.scylla_keyspace, false)
            .build()
            .await
            .expect("raw session");
        let (field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4());
        raw.query_unpaged(
            "INSERT INTO field_state (field_id, farmer_id, crop, stage, soil_moisture) \
             VALUES (?, ?, 'rice', 'heading', 30.0)",
            (field_id, farmer_id),
        )
        .await
        .expect("insert field_state");
        let decision_id = store
            .record_decision(
                &DecisionRecord {
                    field_id,
                    farmer_id: Some(farmer_id),
                    kind: "wait",
                    inputs_json: "{}".into(),
                    output_json: "{}".into(),
                    confidence: 0.8,
                    model_version: "it-1",
                    guard_result: "advise",
                    title: "No watering needed".into(),
                    reason: "Rain expected".into(),
                    soil_moisture: Some(30.0),
                },
                chrono::Utc::now(),
            )
            .await
            .expect("record_decision");
        let app = router(store);

        let (status, body) = get(&app, &format!("/v1/fields/{field_id}/state")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["field_id"], field_id.to_string());
        assert_eq!(body["crop"], "rice");
        assert_eq!(body["last_decision"], "wait");

        let (status, body) = get(&app, &format!("/v1/feed?farmer_id={farmer_id}")).await;
        assert_eq!(status, StatusCode::OK);
        let items = body["items"].as_array().expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["decision_id"], decision_id.to_string());
        assert_eq!(items[0]["title"], "No watering needed");
        assert_eq!(items[0]["status"], "new");

        let (status, body) = get(&app, &format!("/v1/fields/{}/state", Uuid::new_v4())).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "not_found");

        let (status, _) = get(&app, "/v1/fields/not-a-uuid/state").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = get(&app, "/health").await;
        assert_eq!(status, StatusCode::OK);
    }
}
