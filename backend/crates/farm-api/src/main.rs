//! farm-api: REST + JSON for the mobile app and the agronomist dashboard (tech spec §6.2).
//!
//! Routes: health, sign-in (FR-01), farms, fields and devices (FR-02, FR-03), field state, the
//! farmer feed and feedback on its advice (FR-10), and push-token registration (FR-12). Every route except health and sign-in needs an access token. The remaining routes land in Phase 1–3; see
//! the Trello board.

mod alerts;
mod auth;
mod decisions;
mod error;
mod farms;
mod http_metrics;
mod outbreaks;
mod push_tokens;
mod review;
mod weather;

use std::{net::SocketAddr, sync::Arc};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use farm_common::{AuthConfig, Config, OtpDelivery, SmsConfig, Store, Uses, telemetry};
use serde::Deserialize;
use tower_http::{compression::CompressionLayer, cors::CorsLayer, trace::TraceLayer};
use uuid::Uuid;

use crate::{
    auth::{Auth, AuthUser, Role},
    error::ApiError,
    farms::store::FarmStore,
};

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub auth: Arc<Auth>,
    pub farms: FarmStore,
    pub review: review::ReviewStore,
    pub outbreaks: outbreaks::OutbreakStore,
    /// Wakes a field's loop after a manual reading. `None` in route tests.
    pub nats: Option<async_nats::Client>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env(Uses {
        mqtt: false,
        nats: true,
    })?;
    let auth_cfg = AuthConfig::from_env()?;
    telemetry::init("farm-api", cfg.metrics_addr)?;
    let store = Store::connect(&cfg).await?;
    // Read the SMS settings only when codes go by SMS: elsewhere farm-api does not need them.
    let sms = match auth_cfg.otp_delivery {
        OtpDelivery::Sms => farm_notify::sms_sender(&SmsConfig::from_env()?)?,
        _ => Arc::new(farm_notify::LogSms),
    };
    let auth = Auth::new(&auth_cfg, sms, &store, cfg.db_timeout).await?;
    let farms = FarmStore::prepare(store.session().clone(), cfg.db_timeout).await?;
    let review = review::ReviewStore::prepare(store.session().clone(), cfg.db_timeout).await?;
    let outbreaks =
        outbreaks::OutbreakStore::prepare(store.session().clone(), cfg.db_timeout).await?;
    let nats = farm_common::messaging::connect_nats(&cfg).await?;

    let app = router(AppState {
        store,
        auth: Arc::new(auth),
        farms,
        review,
        outbreaks,
        nats: Some(nats),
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
        .route("/v1/auth/refresh", post(auth::routes::refresh))
        .route_layer(middleware::from_fn(http_metrics::track));
    let signed_in = Router::new()
        .route("/v1/fields/{field_id}/state", get(field_state))
        .route("/v1/fields/{field_id}/weather", get(weather::field_weather))
        .route("/v1/feed", get(feed))
        .route("/v1/alerts", get(alerts::list))
        .route("/v1/decisions/{decision_id}", get(decisions::detail))
        .route(
            "/v1/decisions/{decision_id}/feedback",
            post(decisions::feedback),
        )
        .route(
            "/v1/fields/{field_id}/decisions",
            get(decisions::field_decisions),
        )
        .route("/v1/advised-farms", get(review::list_farms))
        .route("/v1/review-queue", get(review::queue))
        .route("/v1/outbreaks", get(outbreaks::list))
        .route("/v1/fields/{field_id}/outbreaks", post(outbreaks::report))
        .route(
            "/v1/decisions/{decision_id}/override",
            post(review::override_decision),
        )
        .route("/v1/push-tokens", post(push_tokens::register))
        .route("/v1/push-tokens/{token}", delete(push_tokens::remove))
        .route(
            "/v1/farms",
            get(farms::routes::list_farms).post(farms::routes::create_farm),
        )
        .route(
            "/v1/farms/{farm_id}/fields",
            get(farms::routes::list_fields).post(farms::routes::create_field),
        )
        .route("/v1/fields/{field_id}", patch(farms::routes::update_field))
        .route(
            "/v1/fields/{field_id}/readings",
            post(farms::routes::add_reading),
        )
        .route(
            "/v1/fields/{field_id}/devices",
            get(farms::routes::list_devices).post(farms::routes::pair_device),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ))
        .route_layer(middleware::from_fn(http_metrics::track));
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
/// Fetching it counts as the app syncing: notifications go by SMS too after 6 hours without.
async fn feed(
    State(app): State<AppState>,
    user: AuthUser,
    Query(q): Query<FeedQuery>,
) -> Result<Response, ApiError> {
    user.require(&[Role::Farmer, Role::Manager])?;
    let (items, ()) = tokio::try_join!(
        app.store.feed(user.user_id, q.limit.clamp(1, 50)),
        app.store.mark_synced(user.user_id, chrono::Utc::now()),
    )?;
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
    use farm_common::{OtpDelivery, Secret, db::DecisionRecord, model::ForecastHour};
    use http_body_util::BodyExt;
    use scylla::client::{session::Session, session_builder::SessionBuilder};
    use scylla::value::CqlTimeuuid;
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
        app_with(None).await
    }

    async fn app_with(test_login: Option<farm_common::TestLogin>) -> (Router, AppState, Session) {
        let cfg = config();
        let store = Store::connect(&cfg).await.expect("connect");
        let auth_cfg = AuthConfig {
            jwt_secret: Some(Secret::new("integration-test-key-integration-test-key")),
            otp_delivery: OtpDelivery::Log,
            test_login,
        };
        let auth = Auth::new(
            &auth_cfg,
            Arc::new(farm_notify::LogSms),
            &store,
            cfg.db_timeout,
        )
        .await
        .expect("auth");
        let farms = FarmStore::prepare(store.session().clone(), cfg.db_timeout)
            .await
            .expect("farm store");
        let review = review::ReviewStore::prepare(store.session().clone(), cfg.db_timeout)
            .await
            .expect("review store");
        let outbreaks = outbreaks::OutbreakStore::prepare(store.session().clone(), cfg.db_timeout)
            .await
            .expect("outbreak store");
        let state = AppState {
            store,
            auth: Arc::new(auth),
            farms,
            review,
            outbreaks,
            nats: None,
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
        send(app, method, uri, token, body, None).await
    }

    async fn send(
        app: &Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
        idempotency_key: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(k) = idempotency_key {
            req = req.header("idempotency-key", k);
        }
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
    async fn lists_the_callers_own_alerts() {
        let (app, state, _raw) = app().await;
        let (farmer_id, field_id) = (Uuid::new_v4(), Uuid::new_v4());
        state
            .store
            .record_notification(
                &farm_common::db::SentNotification {
                    farmer_id,
                    kind: "valve",
                    field_id: Some(field_id),
                    severity: "severe",
                    title: "Valve did not answer",
                    body: "Open it by hand",
                    channels: "push,sms",
                },
                Utc::now(),
            )
            .await
            .expect("record");

        let farmer = token(&state, farmer_id, Role::Farmer);
        let (status, body) = call(&app, "GET", "/v1/alerts", Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["items"].as_array().expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["kind"], "valve");
        assert_eq!(items[0]["severity"], "severe");
        assert_eq!(items[0]["field_id"], field_id.to_string());
        assert_eq!(items[0]["channels"], json!(["push", "sms"]));

        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);
        let (status, body) = call(&app, "GET", "/v1/alerts", Some(&stranger), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["items"], json!([]), "only the caller's own");
        let agronomist = token(&state, Uuid::new_v4(), Role::Agronomist);
        let (status, _) = call(&app, "GET", "/v1/alerts", Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(&app, "GET", "/v1/alerts", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn serves_a_fields_weather_from_its_cells_forecast() {
        let (app, state, raw) = app().await;
        let (field_id, bare_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let cell = format!("it-{}", Uuid::new_v4());
        for (id, grid_cell) in [(field_id, Some(cell.as_str())), (bare_id, None)] {
            raw.query_unpaged(
                "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell) \
                 VALUES (?, ?, ?, 'rice', 'heading', ?)",
                (id, Uuid::new_v4(), farmer_id, grid_cell),
            )
            .await
            .expect("insert field_state");
        }
        let now = Utc::now();
        let start = now - chrono::Duration::seconds(now.timestamp() % 3600);
        let hours: Vec<ForecastHour> = (0..48)
            .map(|i| ForecastHour {
                hour: start + chrono::Duration::hours(i),
                rain_mm: if i == 30 { 3.0 } else { 0.0 },
                temp_c: 31.2,
                humidity: 64.0,
                wind_kmh: 9.0,
                weather_code: Some(if i == 30 { 61 } else { 2 }),
            })
            .collect();
        state
            .store
            .write_forecast(&cell, now, &hours)
            .await
            .expect("write forecast");
        let farmer = token(&state, farmer_id, Role::Farmer);

        let uri = format!("/v1/fields/{field_id}/weather");
        let (status, body) = call(&app, "GET", &uri, Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["temp_c"], 31);
        assert_eq!(body["condition"], "partly_cloudy");
        assert_eq!(body["humidity_pct"], 64);
        assert_eq!(body["rain_in_hours"], 30);
        assert_eq!(body["dry_days"], 1);

        // A field with no grid cell has no forecast.
        let bare = format!("/v1/fields/{bare_id}/weather");
        let (status, body) = call(&app, "GET", &bare, Some(&farmer), None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::NOT_FOUND, &json!("no_forecast"))
        );

        // Someone else's field looks the same as a missing one.
        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);
        let (status, body) = call(&app, "GET", &uri, Some(&stranger), None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::NOT_FOUND, &json!("not_found"))
        );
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
                    action: "wait",
                    litres: None,
                    title: "No watering needed".into(),
                    reason: "Rain expected".into(),
                    soil_moisture: Some(30.0),
                    ends_hold: false,
                    review_farm: None,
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

    /// NFR-09: the largest feed page, at the longest title and reason in a 3-byte script, and a
    /// field state, each under 50 KB before compression.
    #[test]
    fn payloads_stay_under_50_kb() {
        use farm_common::db::{FEED_REASON_MAX, FEED_TITLE_MAX, FeedItem, clip};

        let long = "ក".repeat(1000);
        let item = FeedItem {
            created_at: Uuid::now_v1(&[1; 6]),
            field_id: Uuid::new_v4(),
            decision_id: Uuid::now_v1(&[1; 6]),
            title: clip(&long, FEED_TITLE_MAX).into_owned(),
            reason: clip(&long, FEED_REASON_MAX).into_owned(),
            confidence: 0.123_456_79,
            status: "snoozed".into(),
            action: Some("irrigate".into()),
            litres: Some(12_345.679),
        };
        let page = json!({ "items": vec![item; 50] }).to_string();
        assert!(page.len() < 50_000, "feed page is {} bytes", page.len());

        let state = farm_common::model::FieldState {
            field_id: Uuid::new_v4(),
            farm_id: Some(Uuid::new_v4()),
            farmer_id: Some(Uuid::new_v4()),
            crop: "a".repeat(40),
            stage: "a".repeat(40),
            grid_cell: "-900:-1800".into(),
            soil_moisture: Some(18.0),
            last_reading_at: Some(Utc::now()),
            last_decision: Some("irrigate".into()),
            last_decision_id: Some(Uuid::now_v1(&[1; 6])),
            hold: Some(farm_common::model::Hold {
                kind: "irrigate".into(),
                until: Utc::now(),
                repeat: true,
            }),
            automation_enabled: true,
            auto_threshold: 0.85,
            max_litres_day: 4000.0,
            thresholds: (0..20).map(|i| (format!("threshold_{i}"), 25.0)).collect(),
            weather_alerts: Default::default(),
            outbreak_alerts: Default::default(),
        };
        let state = serde_json::to_string(&state).expect("json");
        assert!(state.len() < 50_000, "field state is {} bytes", state.len());
    }

    fn irrigate(field_id: Uuid, farmer_id: Uuid) -> DecisionRecord<'static> {
        DecisionRecord {
            field_id,
            farmer_id: Some(farmer_id),
            kind: "irrigate",
            inputs_json: "{}".into(),
            output_json: "{}".into(),
            confidence: 0.9,
            model_version: "it-1",
            guard_result: "advise",
            action: "irrigate",
            litres: Some(1200.0),
            title: "Water now: 1200 L".into(),
            reason: "Soil is dry".into(),
            soil_moisture: Some(18.0),
            ends_hold: false,
            review_farm: None,
        }
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn feedback_is_stored_and_holds_back_rejected_advice() {
        let (app, state, raw) = app().await;
        let (field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4());
        raw.query_unpaged(
            "INSERT INTO field_state (field_id, farmer_id, crop, stage) VALUES (?, ?, 'rice', 'heading')",
            (field_id, farmer_id),
        )
        .await
        .expect("insert field_state");
        let older = state
            .store
            .record_decision(&irrigate(field_id, farmer_id), Utc::now())
            .await
            .expect("older decision");
        let latest = state
            .store
            .record_decision(&irrigate(field_id, farmer_id), Utc::now())
            .await
            .expect("latest decision");
        let farmer = token(&state, farmer_id, Role::Farmer);
        let uri = |id: Uuid| format!("/v1/decisions/{id}/feedback");
        let answer = |action: &str| json!({ "action": action, "note": " field is flooded " });

        // Only the farmer whose feed has the decision may answer it.
        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);
        let (status, _) = call(
            &app,
            "POST",
            &uri(latest),
            Some(&stranger),
            Some(answer("reject")),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = call(
            &app,
            "POST",
            &uri(Uuid::new_v4()),
            Some(&farmer),
            Some(answer("reject")),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "not a timeuuid");
        let agronomist = token(&state, Uuid::new_v4(), Role::Agronomist);
        let (status, _) = call(
            &app,
            "POST",
            &uri(latest),
            Some(&agronomist),
            Some(answer("reject")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = call(
            &app,
            "POST",
            &uri(latest),
            Some(&farmer),
            Some(json!({ "action": "maybe" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

        // Rejecting the latest decision stores the answer and holds irrigation back. A retry
        // with the same Idempotency-Key gets the same answer.
        for _ in 0..2 {
            let (status, body) = send(
                &app,
                "POST",
                &uri(latest),
                Some(&farmer),
                Some(answer("reject")),
                Some("k1"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["status"], "rejected");
            assert!(body["hold_until"].is_string(), "{body}");
        }
        let (feedback, note, by): (Option<String>, Option<String>, Option<Uuid>) = raw
            .query_unpaged(
                "SELECT feedback, feedback_note, feedback_by FROM decision_log \
                 WHERE field_id = ? AND month = ? AND decision_id = ?",
                (
                    field_id,
                    farm_common::db::timeuuid_month(latest).expect("month"),
                    CqlTimeuuid::from(latest),
                ),
            )
            .await
            .expect("select decision_log")
            .into_rows_result()
            .expect("rows")
            .single_row()
            .expect("one row");
        assert_eq!(feedback.as_deref(), Some("reject"));
        assert_eq!(note.as_deref(), Some("field is flooded"));
        assert_eq!(by, Some(farmer_id));
        let fs = state
            .store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        let hold = fs.hold.expect("hold");
        assert_eq!((hold.kind.as_str(), hold.repeat), ("irrigate", false));
        let (_, body) = call(&app, "GET", "/v1/feed", Some(&farmer), None).await;
        let status_of = |id: Uuid| {
            body["items"]
                .as_array()
                .expect("items")
                .iter()
                .find(|i| i["decision_id"] == id.to_string())
                .map(|i| i["status"].clone())
        };
        assert_eq!(status_of(latest), Some(json!("rejected")));
        assert_eq!(status_of(older), Some(json!("new")));
        // The status keeps the feed row's TTL rather than outliving it.
        let (ttl_title, ttl_status): (Option<i32>, Option<i32>) = raw
            .query_unpaged(
                "SELECT TTL(title), TTL(status) FROM feed_by_farmer WHERE farmer_id = ? AND created_at = ?",
                (farmer_id, CqlTimeuuid::from(latest)),
            )
            .await
            .expect("select ttl")
            .into_rows_result()
            .expect("rows")
            .single_row()
            .expect("one row");
        let (title, status) = (
            ttl_title.expect("title ttl"),
            ttl_status.expect("status ttl"),
        );
        assert!(
            status <= title + 1,
            "status TTL {status} outlives the row ({title})"
        );

        // An answer to an older decision is stored but leaves the hold alone.
        let (status, body) = call(
            &app,
            "POST",
            &uri(older),
            Some(&farmer),
            Some(json!({ "action": "snooze" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["hold_until"], Value::Null);
        let fs = state
            .store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(
            fs.hold.map(|h| h.repeat),
            Some(false),
            "still the rejection's hold"
        );

        // Changing the answer to accept lifts the hold.
        let (status, body) = call(
            &app,
            "POST",
            &uri(latest),
            Some(&farmer),
            Some(json!({ "action": "accept" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "accepted");
        let fs = state
            .store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(fs.hold, None);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn registers_push_tokens_and_marks_feed_syncs() {
        let (app, state, raw) = app().await;
        let user_id = Uuid::new_v4();
        raw.query_unpaged(
            "INSERT INTO users (user_id, phone, role) VALUES (?, '+85512345678', 'farmer')",
            (user_id,),
        )
        .await
        .expect("insert user");
        let farmer = token(&state, user_id, Role::Farmer);
        let contact = || async {
            state
                .store
                .contact(user_id)
                .await
                .expect("read")
                .expect("contact")
        };
        assert_eq!(contact().await.last_sync_at, None);

        let fcm = "dGVzdA:APA91bH_test-token";
        let body = json!({ "token": fcm, "platform": "android" });
        for _ in 0..2 {
            let (status, _) = call(
                &app,
                "POST",
                "/v1/push-tokens",
                Some(&farmer),
                Some(body.clone()),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::NO_CONTENT,
                "registering again renews it"
            );
        }
        assert_eq!(contact().await.push_tokens, [fcm]);
        let (status, body) = call(
            &app,
            "POST",
            "/v1/push-tokens",
            Some(&farmer),
            Some(json!({ "token": "has space", "platform": "android" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let (status, _) = call(
            &app,
            "POST",
            "/v1/push-tokens",
            Some(&farmer),
            Some(json!({ "token": fcm, "platform": "web" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = call(
            &app,
            "POST",
            "/v1/push-tokens",
            None,
            Some(json!({ "token": fcm, "platform": "ios" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Fetching the feed is a sync.
        let (status, _) = call(&app, "GET", "/v1/feed", Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK);
        let synced = contact().await.last_sync_at.expect("synced");
        assert!((Utc::now() - synced).num_seconds() < 10);

        // Sign-out removes the token; removing it twice is fine.
        for _ in 0..2 {
            let (status, _) = call(
                &app,
                "DELETE",
                &format!("/v1/push-tokens/{fcm}"),
                Some(&farmer),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
        assert!(contact().await.push_tokens.is_empty());
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn the_test_phones_always_get_the_fixed_code() {
        let (test_phone, second, other) = (random_phone(), random_phone(), random_phone());
        let (app, _state, _raw) = app_with(Some(farm_common::TestLogin {
            phone: format!("{test_phone}, {second}"),
            code: "111222".into(),
        }))
        .await;
        for phone in [&test_phone, &second, &other] {
            let (status, body) = call(
                &app,
                "POST",
                "/v1/auth/otp",
                None,
                Some(json!({ "phone": phone })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let verify = |phone: &str, code: &str| json!({ "phone": phone, "code": code });
        let (status, body) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify(&other, "111222")),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "other phones get a random code"
        );
        assert_eq!(body["error"]["code"], "invalid_code");
        let (status, session) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify(&test_phone, "111222")),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{session}");
        assert_eq!(session["user"]["phone"], test_phone);
        let (status, _) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify(&test_phone, "111222")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "still single use");
        let (status, session) = call(
            &app,
            "POST",
            "/v1/auth/verify",
            None,
            Some(verify(&second, "111222")),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "every listed phone: {session}");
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

    /// About 1 ha near Phnom Penh, as `[[lon, lat], …]`.
    fn hectare() -> Value {
        let (lon, lat) = (104.92_f64, 11.56_f64);
        let dlat = 100.0 / 111_195.0;
        let dlon = dlat / lat.to_radians().cos();
        json!([
            [lon, lat],
            [lon + dlon, lat],
            [lon + dlon, lat + dlat],
            [lon, lat + dlat],
            [lon, lat]
        ])
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn stores_manual_readings_for_the_fields_owner() {
        let (app, state, _raw) = app().await;
        let owner_id = Uuid::new_v4();
        let owner = token(&state, owner_id, Role::Farmer);
        let (_, farm) = call(
            &app,
            "POST",
            "/v1/farms",
            Some(&owner),
            Some(json!({ "name": "Farm" })),
        )
        .await;
        let farm_id = farm["farm_id"].as_str().expect("farm_id");
        let (status, field) = call(
            &app,
            "POST",
            &format!("/v1/farms/{farm_id}/fields"),
            Some(&owner),
            Some(json!({ "name": "Plot", "crop": "rice", "boundary": hectare() })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{field}");
        let field_id: Uuid = field["field_id"]
            .as_str()
            .expect("id")
            .parse()
            .expect("uuid");
        let uri = format!("/v1/fields/{field_id}/readings");

        let (status, body) = call(
            &app,
            "POST",
            &uri,
            Some(&owner),
            Some(json!({ "soil_moisture": 21.5 })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let fs = state
            .store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(fs.soil_moisture, Some(21.5));
        let measured: chrono::DateTime<Utc> = body["measured_at"]
            .as_str()
            .expect("at")
            .parse()
            .expect("time");
        let stored = state
            .store
            .readings_since(
                farm_common::model::manual_device_id(field_id),
                measured.date_naive(),
                measured - chrono::Duration::seconds(1),
            )
            .await
            .expect("readings");
        assert_eq!(stored.len(), 1, "kept like a sensor reading");

        // An older reading is stored but does not replace the newer one.
        let earlier = (Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
        let (status, _) = call(
            &app,
            "POST",
            &uri,
            Some(&owner),
            Some(json!({ "soil_moisture": 30.0, "measured_at": earlier })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let fs = state
            .store
            .field_state(field_id)
            .await
            .expect("read")
            .expect("state");
        assert_eq!(fs.soil_moisture, Some(21.5));

        let (status, body) = call(
            &app,
            "POST",
            &uri,
            Some(&owner),
            Some(json!({ "soil_moisture": 140 })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);
        let (status, _) = call(
            &app,
            "POST",
            &uri,
            Some(&stranger),
            Some(json!({ "soil_moisture": 20 })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn farmers_create_farms_and_fields_and_pair_devices() {
        let (app, state, raw) = app().await;
        let owner_id = Uuid::new_v4();
        let owner = token(&state, owner_id, Role::Farmer);

        let (status, body) = call(&app, "GET", "/v1/farms", Some(&owner), None).await;
        assert_eq!((status, &body["items"]), (StatusCode::OK, &json!([])));

        // A retried POST with the same Idempotency-Key makes one farm.
        let new_farm = json!({ "name": "  Demo farm " });
        let (status, farm) = send(
            &app,
            "POST",
            "/v1/farms",
            Some(&owner),
            Some(new_farm.clone()),
            Some("k1"),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{farm}");
        assert_eq!(farm["name"], "Demo farm");
        let (_, again) = send(
            &app,
            "POST",
            "/v1/farms",
            Some(&owner),
            Some(new_farm),
            Some("k1"),
        )
        .await;
        assert_eq!(again["farm_id"], farm["farm_id"]);
        let (_, body) = call(&app, "GET", "/v1/farms", Some(&owner), None).await;
        assert_eq!(body["items"].as_array().map(Vec::len), Some(1));
        let farm_id = farm["farm_id"].as_str().expect("farm_id").to_owned();

        let fields_uri = format!("/v1/farms/{farm_id}/fields");
        let new_field = json!({
            "name": "North paddy", "crop": "Rice", "variety": "jasmine",
            "planting_date": "2026-11-20", "soil_type": "clay loam", "boundary": hectare(),
        });
        let (status, field) = call(
            &app,
            "POST",
            &fields_uri,
            Some(&owner),
            Some(new_field.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{field}");
        assert_eq!(field["crop"], "rice");
        assert_eq!(field["stage"], "seedling");
        assert_eq!(field["grid_cell"], "115:1049");
        assert_eq!(field["planting_date"], "2026-11-20");
        assert_eq!(field["automation_enabled"], false);
        assert_eq!(
            field["boundary"].as_array().map(Vec::len),
            Some(4),
            "closing point dropped"
        );
        let area = field["area_ha"].as_f64().expect("area");
        assert!((area - 1.0).abs() < 0.02, "{area}");
        let field_id = field["field_id"].as_str().expect("field_id").to_owned();

        let (_, body) = call(&app, "GET", &fields_uri, Some(&owner), None).await;
        assert_eq!(body["items"][0]["field_id"], field_id);
        let (status, _) = call(
            &app,
            "GET",
            &format!("/v1/fields/{field_id}/state"),
            Some(&owner),
            None,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "the loop state belongs to the owner"
        );
        let cell: (Uuid,) = raw
            .query_unpaged(
                "SELECT field_id FROM fields_by_cell WHERE grid_cell = '115:1049' AND field_id = ?",
                (Uuid::parse_str(&field_id).expect("uuid"),),
            )
            .await
            .expect("fields_by_cell")
            .into_rows_result()
            .expect("rows")
            .first_row()
            .expect("in its weather cell");
        assert_eq!(cell.0.to_string(), field_id);
        let shard = farm_common::grid::cell_shard("115:1049");
        let listed = state
            .store
            .weather_cells(shard)
            .await
            .expect("weather_cells");
        assert!(
            listed.iter().any(|c| c == "115:1049"),
            "cell listed for the weather puller"
        );

        let mut bad = new_field.clone();
        bad["boundary"] = json!([[104.9, 11.5], [104.9, 11.6]]);
        let (status, body) = call(&app, "POST", &fields_uri, Some(&owner), Some(bad)).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!("invalid_field"))
        );

        // PATCH: automation needs a daily limit; unknown keys are refused.
        let field_uri = format!("/v1/fields/{field_id}");
        let (status, body) = call(
            &app,
            "PATCH",
            &field_uri,
            Some(&owner),
            Some(json!({ "automation_enabled": true })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let (status, body) = call(
            &app,
            "PATCH",
            &field_uri,
            Some(&owner),
            Some(json!({ "colour": "green" })),
        )
        .await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!("invalid_body"))
        );
        let (status, patched) = call(
            &app,
            "PATCH",
            &field_uri,
            Some(&owner),
            Some(json!({
                "stage": "tillering", "automation_enabled": true, "max_litres_day": 3000,
                "thresholds": { "moisture_low": 25, "moisture_high": 35 },
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{patched}");
        assert_eq!(patched["stage"], "tillering");
        assert_eq!(patched["automation_enabled"], true);
        assert_eq!(patched["max_litres_day"], 3000.0);
        assert_eq!(patched["thresholds"]["moisture_high"], 35.0);
        assert_eq!(patched["variety"], "jasmine", "untouched");
        let loop_state = state
            .store
            .field_state(Uuid::parse_str(&field_id).expect("uuid"))
            .await
            .expect("read")
            .expect("state");
        assert!(loop_state.automation_enabled && loop_state.max_litres_day == 3000.0);

        // Pairing: 201 the first time, 200 with a new key after; the key is stored hashed.
        let devices_uri = format!("/v1/fields/{field_id}/devices");
        let device_id = Uuid::new_v4();
        let pair = json!({ "device_id": device_id, "kind": "soil" });
        let (status, paired) =
            call(&app, "POST", &devices_uri, Some(&owner), Some(pair.clone())).await;
        assert_eq!(status, StatusCode::CREATED, "{paired}");
        assert_eq!(
            paired["reading_topic"],
            format!("farm/{farm_id}/device/{device_id}/reading")
        );
        let key = paired["device_key"].as_str().expect("key").to_owned();
        assert_eq!(key.len(), 64);
        let (status, again) =
            call(&app, "POST", &devices_uri, Some(&owner), Some(pair.clone())).await;
        assert_eq!(status, StatusCode::OK);
        let new_key = again["device_key"].as_str().expect("key");
        assert_ne!(new_key, key);
        let (hash,): (String,) = raw
            .query_unpaged(
                "SELECT key_hash FROM devices WHERE device_id = ?",
                (device_id,),
            )
            .await
            .expect("devices")
            .into_rows_result()
            .expect("rows")
            .first_row()
            .expect("row");
        assert_eq!(hash, auth::token::sha256_hex(new_key));
        assert_eq!(
            state
                .store
                .device_field(device_id)
                .await
                .expect("read")
                .map(|f| f.to_string()),
            Some(field_id.clone()),
            "ingest finds it"
        );

        raw.query_unpaged(
            "UPDATE device_status SET last_seen = ?, battery = 3.7 WHERE device_id = ?",
            (Utc::now(), device_id),
        )
        .await
        .expect("device_status");
        let (status, body) = call(&app, "GET", &devices_uri, Some(&owner), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["items"][0]["device_id"], device_id.to_string());
        assert_eq!(body["items"][0]["kind"], "soil");
        assert!((body["items"][0]["battery"].as_f64().expect("battery") - 3.7).abs() < 1e-3);
        assert!(body["items"][0]["last_seen"].is_string());

        // Another farmer sees none of it, and cannot take the device.
        let other_id = Uuid::new_v4();
        let other = token(&state, other_id, Role::Farmer);
        for (method, uri, body) in [
            ("GET", fields_uri.clone(), None),
            ("POST", fields_uri.clone(), Some(new_field.clone())),
            (
                "PATCH",
                field_uri.clone(),
                Some(json!({ "stage": "heading" })),
            ),
            ("GET", devices_uri.clone(), None),
            ("POST", devices_uri.clone(), Some(pair.clone())),
        ] {
            let (status, _) = call(&app, method, &uri, Some(&other), body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}");
        }
        let (_, farm2) = call(
            &app,
            "POST",
            "/v1/farms",
            Some(&other),
            Some(json!({ "name": "Other" })),
        )
        .await;
        let (_, field2) = call(
            &app,
            "POST",
            &format!(
                "/v1/farms/{}/fields",
                farm2["farm_id"].as_str().expect("id")
            ),
            Some(&other),
            Some(new_field),
        )
        .await;
        let (status, body) = call(
            &app,
            "POST",
            &format!(
                "/v1/fields/{}/devices",
                field2["field_id"].as_str().expect("id")
            ),
            Some(&other),
            Some(pair),
        )
        .await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (StatusCode::CONFLICT, &json!("device_taken"))
        );

        let agronomist = token(&state, Uuid::new_v4(), Role::Agronomist);
        let (status, _) = call(&app, "GET", "/v1/farms", Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(&app, "GET", "/v1/farms", None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn explains_a_decision_and_lists_a_fields_history() {
        let (app, state, raw) = app().await;
        let (field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4());
        raw.query_unpaged(
            "INSERT INTO field_state (field_id, farmer_id, crop, stage, thresholds) \
             VALUES (?, ?, 'rice', 'tillering', {'moisture_low': 25.0, 'moisture_high': 35.0})",
            (field_id, farmer_id),
        )
        .await
        .expect("insert field_state");
        let now = Utc::now();
        // A reading entered by hand two hours before the decision is in its chart.
        let reading = std::collections::HashMap::from([("soil_moisture".to_owned(), 18.5)]);
        state
            .store
            .insert_reading(
                farm_common::model::manual_device_id(field_id),
                now - chrono::Duration::hours(2),
                &reading,
                None,
            )
            .await
            .expect("reading");
        let decision_id = state
            .store
            .record_decision(
                &DecisionRecord {
                    inputs_json: r#"{"rain_12h_mm":0.4,"water_used_today":300}"#.into(),
                    output_json:
                        r#"{"kind":"irrigate","litres":1100,"confidence":0.9,"reason":"Soil is dry"}"#
                            .into(),
                    guard_result: "automation_off",
                    litres: Some(1100.0),
                    ..irrigate(field_id, farmer_id)
                },
                now,
            )
            .await
            .expect("decision");
        let farmer = token(&state, farmer_id, Role::Farmer);
        let stranger = token(&state, Uuid::new_v4(), Role::Farmer);

        let detail = format!("/v1/decisions/{decision_id}");
        let (status, body) = call(&app, "GET", &detail, Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["action"], "irrigate");
        assert_eq!(body["litres"], 1100.0);
        assert_eq!(body["reason"], "Soil is dry");
        assert_eq!(body["title"], "Water now: 1200 L");
        assert_eq!(body["status"], "new");
        assert_eq!(
            body["checks_passed"],
            json!(["daily_water_cap", "rain_forecast", "stale_data"])
        );
        assert_eq!(body["water_used_today"], 300.0);
        assert_eq!(body["target"], json!({ "low": 25.0, "high": 35.0 }));
        assert_eq!(
            body["moisture_24h"].as_array().map(Vec::len),
            Some(1),
            "{body}"
        );
        assert_eq!(body["moisture_24h"][0]["pct"], 18.5);
        let (status, _) = call(&app, "GET", &detail, Some(&stranger), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "not in their feed");

        // The feed carries the action for the app's icons.
        let (_, feed) = call(&app, "GET", "/v1/feed", Some(&farmer), None).await;
        assert_eq!(feed["items"][0]["action"], "irrigate", "{feed}");
        assert_eq!(feed["items"][0]["litres"], 1100.0);

        let history = format!("/v1/fields/{field_id}/decisions?limit=5");
        let (status, body) = call(&app, "GET", &history, Some(&farmer), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["items"].as_array().map(Vec::len), Some(1), "{body}");
        assert_eq!(body["items"][0]["decision_id"], decision_id.to_string());
        let (status, _) = call(&app, "GET", &history, Some(&stranger), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn agronomists_report_outbreaks_and_see_them_on_the_map() {
        let (app, state, raw) = app().await;
        // A random whole-degree region, so runs do not see each other's reports.
        let r = Uuid::new_v4();
        let r = r.as_bytes();
        let (lat0, lon0) = (
            -50.0 + f64::from(r[0] % 100),
            -170.0 + f64::from(u16::from_le_bytes([r[1], r[2]]) % 340),
        );
        let region =
            farm_common::grid::region_of(&farm_common::grid::cell_for(lat0, lon0)).expect("region");
        let tag = &r.map(|b| format!("{b:02x}")).concat()[..8];
        let square = |lat: f64, lon: f64| {
            json!([
                [lon, lat],
                [lon + 0.001, lat],
                [lon + 0.001, lat + 0.001],
                [lon, lat + 0.001]
            ])
            .to_string()
        };
        // Two farms in the region: one this agronomist advises, one another agronomist advises.
        let farmer_id = Uuid::new_v4();
        let (mine, theirs) = (Uuid::new_v4(), Uuid::new_v4());
        let (my_field, their_field, no_place) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let fields = [
            (mine, my_field, lat0 + 0.21, lon0 + 0.21, true),
            (theirs, their_field, lat0 + 0.62, lon0 + 0.62, true),
            (mine, no_place, lat0, lon0, false),
        ];
        for (farm_id, field_id, lat, lon, placed) in fields {
            let boundary = placed.then(|| square(lat, lon));
            let cell = placed.then(|| farm_common::grid::cell_for(lat + 0.0005, lon + 0.0005));
            raw.query_unpaged(
                "INSERT INTO fields_by_farm (farm_id, field_id, name, crop, boundary) VALUES (?, ?, 'Block', 'rice', ?)",
                (farm_id, field_id, boundary),
            )
            .await
            .expect("field");
            raw.query_unpaged(
                "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, grid_cell) VALUES (?, ?, ?, 'rice', ?)",
                (field_id, farm_id, farmer_id, cell),
            )
            .await
            .expect("field_state");
        }
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        for (agronomist, farm) in [(me, mine), (other, theirs)] {
            raw.query_unpaged(
                "INSERT INTO advised_farms (agronomist_id, farm_id) VALUES (?, ?)",
                (agronomist, farm),
            )
            .await
            .expect("advised_farms");
        }
        let (me_token, other_token) = (
            token(&state, me, Role::Agronomist),
            token(&state, other, Role::Agronomist),
        );
        let report = |field: Uuid| format!("/v1/fields/{field}/outbreaks");
        let farmer = token(&state, farmer_id, Role::Farmer);

        // Only agronomists report, only on fields they advise, and only where the field is.
        let body = json!({ "pest": "Brown planthopper" });
        let (status, _) = call(
            &app,
            "POST",
            &report(my_field),
            Some(&farmer),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = call(
            &app,
            "POST",
            &report(their_field),
            Some(&me_token),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, err) =
            call(&app, "POST", &report(no_place), Some(&me_token), Some(body)).await;
        assert_eq!(
            (status, &err["error"]["code"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!("no_location"))
        );
        let (status, err) = call(
            &app,
            "POST",
            &report(my_field),
            Some(&me_token),
            Some(json!({ "pest": " " })),
        )
        .await;
        assert_eq!(
            (status, &err["error"]["code"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!("invalid_outbreak"))
        );

        let (mine_pest, their_pest) = (
            format!("Brown planthopper {tag}"),
            format!("Leaf blast {tag}"),
        );
        let (status, created) = call(
            &app,
            "POST",
            &report(my_field),
            Some(&me_token),
            Some(json!({ "pest": mine_pest, "note": "On a third of the hills" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["region_id"], region);
        assert_eq!(created["advised"], true);
        let (status, _) = call(
            &app,
            "POST",
            &report(their_field),
            Some(&other_token),
            Some(json!({ "pest": their_pest, "note": "Near the canal" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        let (status, map) = call(&app, "GET", "/v1/outbreaks", Some(&me_token), None).await;
        assert_eq!(status, StatusCode::OK, "{map}");
        assert_eq!(map["regions"], json!([region]));
        let items = map["items"].as_array().expect("items");
        let find = |pest: &str| {
            items
                .iter()
                .find(|i| i["pest"] == pest)
                .cloned()
                .expect(pest)
        };
        let (own, near) = (find(&mine_pest), find(&their_pest));
        let pos = |i: &Value| {
            (
                i["location"]["lat"].as_f64().expect("lat"),
                i["location"]["lon"].as_f64().expect("lon"),
            )
        };
        // Reports carry the field's crop: nearby loops warn farmers growing it (card #30).
        assert_eq!(
            (own["crop"].as_str(), near["crop"].as_str()),
            (Some("rice"), Some("rice"))
        );
        // My report: at the field, with its names and note.
        assert_eq!(
            (own["field_id"].as_str(), own["note"].as_str()),
            (
                Some(my_field.to_string().as_str()),
                Some("On a third of the hills")
            )
        );
        let (lat, lon) = pos(&own);
        assert!(
            (lat - (lat0 + 0.2105)).abs() < 1e-6 && (lon - (lon0 + 0.2105)).abs() < 1e-6,
            "{own}"
        );
        // The other farm's: only its weather cell, no field, farm or note.
        assert_eq!(near["advised"], false);
        for hidden in ["field_id", "farm_name", "field_name", "note"] {
            assert!(near.get(hidden).is_none(), "{hidden} leaked: {near}");
        }
        let cell = farm_common::grid::cell_for(lat0 + 0.6205, lon0 + 0.6205);
        let (clat, clon) = farm_common::grid::cell_center(&cell).expect("cell");
        assert_eq!(pos(&near), (clat, clon));
        let at = |i: &Value| i["reported_at"].as_str().map(str::to_owned);
        assert!(
            items.iter().position(|i| i["pest"] == their_pest)
                < items.iter().position(|i| i["pest"] == mine_pest),
            "newest first"
        );
        assert!(at(&near) >= at(&own));

        let (_, farms) = call(&app, "GET", "/v1/advised-farms", Some(&me_token), None).await;
        let placed = farms["items"][0]["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .filter(|f| f["location"].is_object())
            .count();
        assert_eq!(placed, 1, "{farms}");
    }

    #[tokio::test]
    #[ignore = "needs ScyllaDB with the schema applied: run `make it`"]
    async fn agronomists_review_and_override_advice() {
        let (app, state, raw) = app().await;
        let (farm_id, field_id, farmer_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        for (cql, ok) in [(
            "INSERT INTO farms_by_owner (owner_id, farm_id, name) VALUES (?, ?, 'Hill farm')",
            "farm",
        )] {
            raw.query_unpaged(cql, (farmer_id, farm_id))
                .await
                .expect(ok);
        }
        raw.query_unpaged(
            "INSERT INTO fields_by_farm (farm_id, field_id, name, crop) VALUES (?, ?, 'East block', 'maize')",
            (farm_id, field_id),
        )
        .await
        .expect("field");
        raw.query_unpaged(
            "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, stage) VALUES (?, ?, ?, 'maize', 'vegetative')",
            (field_id, farm_id, farmer_id),
        )
        .await
        .expect("field_state");
        let now = Utc::now();
        // The engine queues advice it is unsure of.
        let unsure = state
            .store
            .record_decision(
                &DecisionRecord {
                    confidence: 0.62,
                    review_farm: Some(farm_id),
                    ..irrigate(field_id, farmer_id)
                },
                now,
            )
            .await
            .expect("unsure decision");
        // A sure one is not queued until the farmer says it is wrong.
        let reported = state
            .store
            .record_decision(&irrigate(field_id, farmer_id), now)
            .await
            .expect("reported decision");
        let farmer = token(&state, farmer_id, Role::Farmer);
        let (status, body) = call(
            &app,
            "POST",
            &format!("/v1/decisions/{reported}/feedback"),
            Some(&farmer),
            Some(json!({ "action": "reject", "note": "It rained last night" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // Farmers have no queue; an agronomist sees only the farms they advise.
        let (status, _) = call(&app, "GET", "/v1/review-queue", Some(&farmer), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let agronomist_id = Uuid::new_v4();
        let agronomist = token(&state, agronomist_id, Role::Agronomist);
        let (_, body) = call(&app, "GET", "/v1/review-queue", Some(&agronomist), None).await;
        assert_eq!(body["items"], json!([]));
        raw.query_unpaged(
            "INSERT INTO advised_farms (agronomist_id, farm_id) VALUES (?, ?)",
            (agronomist_id, farm_id),
        )
        .await
        .expect("advised_farms");

        let (status, body) = call(&app, "GET", "/v1/advised-farms", Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["items"][0]["name"], "Hill farm");
        assert_eq!(body["items"][0]["fields"][0]["name"], "East block");

        let (status, body) = call(&app, "GET", "/v1/review-queue", Some(&agronomist), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["items"].as_array().expect("items");
        assert_eq!(items.len(), 2, "{body}");
        assert_eq!(
            items[0]["decision_id"],
            reported.to_string(),
            "newest first"
        );
        assert_eq!(items[0]["why"], "farmer_reported");
        assert_eq!(items[0]["note"], "It rained last night");
        assert_eq!(items[1]["decision_id"], unsure.to_string());
        assert_eq!(items[1]["why"], "low_confidence");
        assert_eq!(
            (
                &items[1]["farm_name"],
                &items[1]["field_name"],
                &items[1]["crop"]
            ),
            (&json!("Hill farm"), &json!("East block"), &json!("maize"))
        );

        // A change needs the new advice; a stranger's override finds nothing.
        let override_uri = |id: Uuid| format!("/v1/decisions/{id}/override");
        let (status, body) = call(
            &app,
            "POST",
            &override_uri(reported),
            Some(&agronomist),
            Some(json!({ "field_id": field_id, "action": "change" })),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let stranger = token(&state, Uuid::new_v4(), Role::Agronomist);
        let (status, _) = call(
            &app,
            "POST",
            &override_uri(unsure),
            Some(&stranger),
            Some(json!({ "field_id": field_id, "action": "approve" })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Approve keeps the advice; change replaces it in the farmer's feed.
        let (status, body) = call(
            &app,
            "POST",
            &override_uri(unsure),
            Some(&agronomist),
            Some(json!({ "field_id": field_id, "action": "approve" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = call(
            &app,
            "POST",
            &override_uri(reported),
            Some(&agronomist),
            Some(json!({
                "field_id": field_id,
                "action": "change",
                "advice": "Skip watering today",
                "note": "The rain filled the root zone."
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let (_, body) = call(&app, "GET", "/v1/review-queue", Some(&agronomist), None).await;
        assert_eq!(body["items"], json!([]), "both reviewed");
        let (_, body) = call(&app, "GET", "/v1/feed", Some(&farmer), None).await;
        let feed = body["items"].as_array().expect("feed");
        let item = |id: Uuid| {
            feed.iter()
                .find(|i| i["decision_id"] == id.to_string())
                .expect("feed item")
        };
        let changed = item(reported);
        assert_eq!(
            (
                &changed["title"],
                &changed["reason"],
                &changed["action"],
                &changed["status"]
            ),
            (
                &json!("Skip watering today"),
                &json!("The rain filled the root zone."),
                &json!("agronomist"),
                &json!("new")
            )
        );
        assert_eq!(item(unsure)["action"], "irrigate", "approved: unchanged");

        let rows = raw
            .query_unpaged(
                "SELECT agronomist_id, action, advice FROM decision_overrides WHERE field_id = ?",
                (field_id,),
            )
            .await
            .expect("overrides")
            .into_rows_result()
            .expect("rows");
        let mut overrides: Vec<(Uuid, String, Option<String>)> = rows
            .rows()
            .expect("typed")
            .map(|r| r.expect("row"))
            .collect();
        overrides.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(
            overrides,
            vec![
                (agronomist_id, "approve".into(), None),
                (
                    agronomist_id,
                    "change".into(),
                    Some("Skip watering today".into())
                ),
            ]
        );
    }
}
