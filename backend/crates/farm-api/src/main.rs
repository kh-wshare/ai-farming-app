//! farm-api: REST + JSON for the mobile app and the agronomist dashboard (tech spec §6.2).
//!
//! Routes: health, sign-in (FR-01), field state and the farmer feed. Every route except health
//! and sign-in needs an access token. The remaining routes land in Phase 1–3; see
//! the Trello board.

mod auth;
mod error;

use std::{net::SocketAddr, sync::Arc};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use farm_common::{AuthConfig, Config, Store, Uses, telemetry};
use serde::Deserialize;
use tower_http::{compression::CompressionLayer, cors::CorsLayer, trace::TraceLayer};
use uuid::Uuid;

use crate::{
    auth::{Auth, AuthUser, Role},
    error::ApiError,
};

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env(Uses::default())?;
    let auth_cfg = AuthConfig::from_env()?;
    telemetry::init("farm-api", cfg.metrics_addr)?;
    let store = Store::connect(&cfg).await?;
    let auth = Auth::new(&auth_cfg, &store, cfg.db_timeout).await?;

    let app = router(AppState {
        store,
        auth: Arc::new(auth),
    });
    let addr: SocketAddr = cfg.http_addr;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, otp_delivery = ?auth_cfg.otp_delivery, "api listening");
    axum::serve(listener, app).await?;
    Ok(())
}

fn router(state: AppState) -> Router {
    let public = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/auth/otp", post(auth::routes::request_code))
        .route("/v1/auth/verify", post(auth::routes::verify))
        .route("/v1/auth/refresh", post(auth::routes::refresh));
    let signed_in = Router::new()
        .route("/v1/fields/{field_id}/state", get(field_state))
        .route("/v1/feed", get(feed))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ));
    public
        .merge(signed_in)
        .layer(CompressionLayer::new())
        // TODO(Phase 5): restrict origins to the dashboard's domain.
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// A field's state: for its farmer, or an agronomist who advises the farm. 404 for any other
/// field, so ids of other farmers' fields cannot be probed.
async fn field_state(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager, Role::Agronomist])?;
    match app.store.field_state(field_id).await? {
        Some(s) if app.auth.can_see_field(&user, &s).await? => Ok(Json(s).into_response()),
        _ => Err(ApiError::not_found()),
    }
}

#[derive(Deserialize)]
struct FeedQuery {
    #[serde(default = "default_limit")]
    limit: i32,
}

fn default_limit() -> i32 {
    20
}

/// The caller's own feed. A `farmer_id` in the query string (older app builds) is ignored.
async fn feed(
    State(app): State<AppState>,
    user: AuthUser,
    Query(q): Query<FeedQuery>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager])?;
    let items = app.store.feed(user.user_id, q.limit.clamp(1, 50)).await?;
    Ok(Json(serde_json::json!({ "items": items })).into_response())
}

/// Route tests against a live ScyllaDB with the schema applied; ignored by a plain `cargo test`.
/// Run them with `make it`.
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use chrono::Utc;
    use farm_common::{OtpDelivery, Secret, db::DecisionRecord};
    use http_body_util::BodyExt;
    use scylla::client::{session::Session, session_builder::SessionBuilder};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn config() -> Config {
        Config::from_lookup(Uses::default(), |key| match key {
            "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
            _ => std::env::var(key).ok(),
        })
        .expect("test config")
    }

    async fn app() -> (Router, AppState, Session) {
        let cfg = config();
        let store = Store::connect(&cfg).await.expect("connect");
        let auth_cfg = AuthConfig {
            jwt_secret: Some(Secret::new("integration-test-key-integration-test-key")),
            otp_delivery: OtpDelivery::Log,
        };
        let auth = Auth::new(&auth_cfg, &store, cfg.db_timeout)
            .await
            .expect("auth");
        let state = AppState {
            store,
            auth: Arc::new(auth),
        };
        let raw = SessionBuilder::new()
            .known_nodes(&cfg.scylla_nodes)
            .use_keyspace(&cfg.scylla_keyspace, false)
            .build()
            .await
            .expect("raw session");
        (router(state.clone()), state, raw)
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .expect("request");
        let res = app.clone().oneshot(req).await.expect("response");
        let status = res.status();
        let bytes = res.into_body().collect().await.expect("body").to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    fn token(state: &AppState, user_id: Uuid, role: Role) -> String {
        state
            .auth
            .tokens
            .issue(user_id, role, Utc::now())
            .expect("token")
    }

    fn random_phone() -> String {
        format!("+1555{:07}", rand::random::<u32>() % 10_000_000)
    }

    /// Replaces the phone's code with `code`, as if it had been sent by SMS.
    async fn set_code(state: &AppState, phone: &str, code: &str) {
        let store = &state.auth.store;
        let previous = store.code(phone).await.expect("read code");
        let stored = store
            .put_code(
                phone,
                &state.auth.codes.hash(phone, code),
                Utc::now(),
                300,
                previous.as_ref(),
            )
            .await
            .expect("put code");
        assert!(stored, "code stored");
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn serves_field_state_and_feed_only_to_who_may_see_them() {
        let (app, state, raw) = app().await;
        let (field_id, farm_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        raw.query_unpaged(
            "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, stage, soil_moisture) \
             VALUES (?, ?, ?, 'rice', 'heading', 30.0)",
            (field_id, farm_id, farmer_id),
        )
        .await
        .expect("insert field_state");
        let decision_id = state
            .store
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
                Utc::now(),
            )
            .await
            .expect("record_decision");
        let farmer = token(&state, farmer_id, Role::Farmer);
        let state_uri = format!("/v1/fields/{field_id}/state");

        let (status, body) = call(&app, "GET", &state_uri, Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["field_id"], field_id.to_string());
        assert_eq!(body["farm_id"], farm_id.to_string());
        assert_eq!(body["crop"], "rice");
        assert_eq!(body["last_decision"], "wait");

        // The feed is the caller's own, whatever farmer_id an old app build sends.
        let (status, body) = call(
            &app,
            "GET",
            &format!("/v1/feed?farmer_id={}", Uuid::new_v4()),
            Some(&farmer),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let items = body["items"].as_array().expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["decision_id"], decision_id.to_string());
        assert_eq!(items[0]["status"], "new");

        // No token, or a bad one: 401 before the handler runs.
        for t in [None, Some("not-a-token")] {
            let (status, body) = call(&app, "GET", &state_uri, t, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{t:?}");
            assert_eq!(body["error"]["code"], "unauthorized");
        }
        let (status, _) = call(&app, "GET", "/v1/feed", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Someone else's field looks the same as a missing one.
        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);
        let (status, body) = call(&app, "GET", &state_uri, Some(&stranger), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "not_found");
        let (status, body) = call(&app, "GET", &state_uri, Some(&stranger), None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::NOT_FOUND, &json!("not_found"))
        );

        // An agronomist sees the fields of farms they advise, and has no feed.
        let agronomist_id = Uuid::new_v4();
        let agronomist = token(&state, agronomist_id, Role::Agronomist);
        let (status, _) = call(&app, "GET", &state_uri, Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        raw.query_unpaged(
            "INSERT INTO advised_farms (agronomist_id, farm_id) VALUES (?, ?)",
            (agronomist_id, farm_id),
        )
        .await
        .expect("insert advised_farms");
        let (status, _) = call(&app, "GET", &state_uri, Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = call(&app, "GET", "/v1/feed", Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "forbidden");

        let (status, _) = call(
            &app,
            "GET",
            "/v1/fields/not-a-uuid/state",
            Some(&farmer),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = call(&app, "GET", "/health", None, None).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn signs_in_with_a_code_and_rotates_refresh_tokens() {
        let (app, state, _raw) = app().await;
        let phone = random_phone();
        let spaced = format!("{} {}", &phone[..5], &phone[5..]);

        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/otp",
            None,
            Some(json!({ "phone": spaced })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["resend_after_secs"], 60);
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/otp",
            None,
            Some(json!({ "phone": phone })),
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(body["error"]["code"], "resend_too_soon");

        set_code(&state, &phone, "246810").await;
        let verify =
            |code: &str| json!({ "phone": phone, "code": code, "name": " Sokha ", "lang": "km" });
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify("111111")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_code");

        let (status, session) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify("246810")),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{session}");
        assert_eq!(session["token_type"], "Bearer");
        assert_eq!(session["expires_in"], 900);
        assert_eq!(session["user"]["phone"], phone);
        assert_eq!(session["user"]["name"], "Sokha");
        assert_eq!(session["user"]["lang"], "km");
        assert_eq!(session["user"]["role"], "farmer");
        let user_id = session["user"]["user_id"]
            .as_str()
            .expect("user_id")
            .to_owned();

        // A code signs in once.
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify("246810")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "code_expired");

        let access = session["access_token"].as_str().expect("access");
        let (status, body) = call(&app, "GET", "/v1/feed", Some(access), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["items"], json!([]));

        // Refresh tokens are single use.
        let first = session["refresh_token"]
            .as_str()
            .expect("refresh")
            .to_owned();
        let refresh = |t: &str| json!({ "refresh_token": t });
        let (status, next) = call(
            &app,
            "POST",
            "/v1/auth/refresh",
            None,
            Some(refresh(&first)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{next}");
        assert_eq!(next["user"]["user_id"], user_id);
        let second = next["refresh_token"].as_str().expect("refresh");
        assert_ne!(second, first);
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/refresh",
            None,
            Some(refresh(&first)),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], "invalid_refresh_token");
        let (status, _) = call(
            &app,
            "POST",
            "/v1/auth/refresh",
            None,
            Some(refresh(second)),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // Signing in again finds the same account, and keeps its name.
        set_code(&state, &phone, "135790").await;
        let (status, again) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(json!({ "phone": phone, "code": "135790", "name": "Other" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(again["user"]["user_id"], user_id);
        assert_eq!(again["user"]["name"], "Sokha");
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn locks_a_code_after_five_wrong_guesses_and_rejects_bad_input() {
        let (app, state, _raw) = app().await;
        let phone = random_phone();
        set_code(&state, &phone, "424242").await;
        for _ in 0..5 {
            let (status, body) = call(
                &app,
                "POST",
                "/v1/auth/verify",
                None,
                Some(json!({ "phone": phone, "code": "000000" })),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"]["code"], "invalid_code");
        }
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(json!({ "phone": phone, "code": "424242" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "too_many_attempts");

        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/otp",
            None,
            Some(json!({ "phone": "012 345 678" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "invalid_phone");
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/otp",
            None,
            Some(json!({ "tel": phone })),
        )
        .await;
        assert!(status.is_client_error(), "{status}");
        assert_eq!(body["error"]["code"], "invalid_body");
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(json!({ "phone": random_phone(), "code": "123456" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "code_expired");
    }
}
