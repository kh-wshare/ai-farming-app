//! `/v1/farms`, `/v1/farms/{farm_id}/fields`, `PATCH /v1/fields/{field_id}` and
//! `/v1/fields/{field_id}/devices` (tech spec §6.2).

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use farm_common::model::FieldState;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    DEFAULT_AUTO_THRESHOLD, DEFAULT_STAGE, Farm, Field, FieldDetails, FieldPatch, FieldSettings,
    NewFarm, NewField, apply_patch, clean_device_kind, clean_label, clean_name, geo, new_id,
    store::{FieldStart, Pairing},
};
use crate::{
    AppState,
    auth::{AuthUser, Role, token},
    error::ApiError,
};

const OWNERS: &[Role] = &[Role::Farmer, Role::Manager];

fn invalid(message: String) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_field", message)
}

fn idempotency_key(headers: &HeaderMap) -> Option<&str> {
    headers.get("idempotency-key").and_then(|v| v.to_str().ok())
}

fn items<T: Serialize>(items: Vec<T>) -> Response {
    Json(serde_json::json!({ "items": items })).into_response()
}

/// The caller's field with its details; 404 unless the caller owns it.
async fn owned_field(
    app: &AppState,
    user: &AuthUser,
    field_id: Uuid,
) -> Result<(FieldState, FieldDetails), ApiError> {
    let state = app
        .store
        .field_state(field_id)
        .await?
        .filter(|s| s.farmer_id == Some(user.user_id))
        .ok_or_else(ApiError::not_found)?;
    let farm_id = state.farm_id.ok_or_else(ApiError::not_found)?;
    let details = app
        .farms
        .field(farm_id, field_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    Ok((state, details))
}

pub async fn list_farms(State(app): State<AppState>, user: AuthUser) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    Ok(items(app.farms.farms(user.user_id).await?))
}

pub async fn create_farm(
    State(app): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    body: Result<Json<NewFarm>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    let Json(req) = body?;
    let farm = Farm {
        farm_id: new_id(user.user_id, "farm", idempotency_key(&headers)),
        name: clean_name(&req.name, "name").map_err(invalid)?,
    };
    app.farms.create_farm(user.user_id, &farm).await?;
    Ok((StatusCode::CREATED, Json(farm)).into_response())
}

pub async fn list_fields(
    State(app): State<AppState>,
    user: AuthUser,
    Path(farm_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    app.farms
        .farm(user.user_id, farm_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let fields = app.farms.fields(farm_id).await?;
    let states =
        futures::future::try_join_all(fields.iter().map(|f| app.store.field_state(f.field_id)))
            .await?;
    Ok(items(
        fields
            .into_iter()
            .zip(states)
            .map(|(d, s)| Field::new(d, s.as_ref()))
            .collect(),
    ))
}

pub async fn create_field(
    State(app): State<AppState>,
    user: AuthUser,
    Path(farm_id): Path<Uuid>,
    headers: HeaderMap,
    body: Result<Json<NewField>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    app.farms
        .farm(user.user_id, farm_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let Json(req) = body?;

    let ring = geo::validate(&req.boundary).map_err(invalid)?;
    let area_ha = match req.area_ha {
        Some(a) if a.is_finite() && a > 0.0 && f64::from(a) <= geo::MAX_AREA_HA => a,
        Some(_) => {
            return Err(invalid(format!(
                "area_ha must be above 0 and at most {} ha",
                geo::MAX_AREA_HA
            )));
        }
        None => geo::area_ha(&ring) as f32,
    };
    let optional = |v: Option<String>, what| v.map(|v| clean_label(&v, what)).transpose();
    let details = FieldDetails {
        field_id: new_id(user.user_id, "field", idempotency_key(&headers)),
        farm_id,
        name: clean_name(&req.name, "name").map_err(invalid)?,
        crop: clean_label(&req.crop, "crop").map_err(invalid)?,
        variety: optional(req.variety, "variety").map_err(invalid)?,
        planting_date: req.planting_date,
        soil_type: optional(req.soil_type, "soil_type").map_err(invalid)?,
        area_ha,
        boundary: ring,
    };
    let stage = match req.stage {
        Some(s) => clean_label(&s, "stage").map_err(invalid)?,
        None => DEFAULT_STAGE.to_owned(),
    };
    let (lat, lon) = geo::centroid(&details.boundary);
    let grid_cell = farm_common::grid::cell_for(lat, lon);
    app.farms
        .create_field(
            &details,
            &FieldStart {
                owner_id: user.user_id,
                stage: &stage,
                grid_cell: &grid_cell,
                auto_threshold: DEFAULT_AUTO_THRESHOLD,
            },
        )
        .await?;
    let state = app.store.field_state(details.field_id).await?;
    Ok((
        StatusCode::CREATED,
        Json(Field::new(details, state.as_ref())),
    )
        .into_response())
}

pub async fn update_field(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
    body: Result<Json<FieldPatch>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    let (state, mut details) = owned_field(&app, &user, field_id).await?;
    let Json(patch) = body?;
    let mut settings = FieldSettings::from(&state);
    apply_patch(&mut details, &mut settings, patch).map_err(invalid)?;
    app.farms.update_field(&details, &settings).await?;
    let state = app.store.field_state(field_id).await?;
    Ok(Json(Field::new(details, state.as_ref())).into_response())
}

pub async fn list_devices(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    owned_field(&app, &user, field_id).await?;
    Ok(items(app.farms.devices(field_id).await?))
}

#[derive(Deserialize)]
pub struct PairRequest {
    /// From the QR code on the device.
    device_id: Uuid,
    kind: String,
}

#[derive(Serialize)]
pub struct Paired {
    device_id: Uuid,
    kind: &'static str,
    /// The device's secret. Shown only in this answer; only its hash is stored. Pairing the
    /// same device again issues a new key and voids the old one.
    device_key: String,
    /// Where the device publishes readings (tech spec §6.1).
    reading_topic: String,
}

pub async fn pair_device(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
    body: Result<Json<PairRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    let (state, _) = owned_field(&app, &user, field_id).await?;
    let farm_id = state.farm_id.ok_or_else(ApiError::not_found)?;
    let Json(req) = body?;
    let kind = clean_device_kind(&req.kind).map_err(invalid)?;

    let device_key = token::random_token();
    let outcome = app
        .farms
        .pair_device(
            req.device_id,
            field_id,
            kind,
            &token::sha256_hex(&device_key),
            Utc::now(),
        )
        .await?;
    let status = match outcome {
        Pairing::Paired => StatusCode::CREATED,
        Pairing::Rekeyed => StatusCode::OK,
        Pairing::Taken => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "device_taken",
                "This device is paired with another field",
            ));
        }
    };
    tracing::info!(device_id = %req.device_id, %field_id, kind, ?outcome, "device paired");
    let body = Paired {
        device_id: req.device_id,
        kind,
        device_key,
        reading_topic: format!("farm/{farm_id}/device/{}/reading", req.device_id),
    };
    Ok((status, Json(body)).into_response())
}
