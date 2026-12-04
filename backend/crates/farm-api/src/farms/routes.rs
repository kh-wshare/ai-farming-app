//! `/v1/farms`, `/v1/farms/{farm_id}/fields`, `PATCH /v1/fields/{field_id}` and
//! `/v1/fields/{field_id}/devices` (tech spec §6.2).

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use std::collections::HashMap;

use farm_common::model::{FieldState, WakeEvent, WakeReason, manual_device_id, wake_shard};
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

#[derive(Deserialize)]
pub struct ManualReading {
    /// Volumetric soil moisture, percent.
    soil_moisture: f32,
    /// When it was measured; now when left out.
    #[serde(default)]
    measured_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Serialize)]
struct ReadingStored {
    field_id: Uuid,
    soil_moisture: f32,
    measured_at: chrono::DateTime<Utc>,
}

/// How old a hand-measured reading may be.
const MANUAL_MAX_AGE: chrono::Duration = chrono::Duration::days(7);

/// `POST /v1/fields/{field_id}/readings`: soil moisture measured by hand, for fields without a
/// sensor (FR-03). Stored like a sensor reading (under [`manual_device_id`]), it becomes the
/// field's moisture unless a newer reading exists, and wakes the field's loop for fresh advice.
pub async fn add_reading(
    State(app): State<AppState>,
    user: AuthUser,
    Path(field_id): Path<Uuid>,
    body: Result<Json<ManualReading>, JsonRejection>,
) -> Result<Response, ApiError> {
    user.require(OWNERS)?;
    let (state, _) = owned_field(&app, &user, field_id).await?;
    let Json(req) = body?;
    let now = Utc::now();
    let measured_at = check_reading(req.soil_moisture, req.measured_at, now).map_err(invalid)?;

    let metrics = HashMap::from([("soil_moisture".to_owned(), req.soil_moisture)]);
    app.store
        .insert_reading(manual_device_id(field_id), measured_at, &metrics, None)
        .await?;
    if state.last_reading_at.is_none_or(|t| measured_at > t) {
        app.store
            .update_field_observed(field_id, req.soil_moisture, measured_at)
            .await?;
    }
    if let Some(nats) = &app.nats {
        let wake = WakeEvent {
            field_id,
            reason: WakeReason::Data,
            ts: now,
        };
        // The loop's 15-minute timer picks the reading up anyway: a failed wake only delays it.
        let sent = nats
            .publish(
                format!("wake.{}", wake_shard(field_id)),
                serde_json::to_vec(&wake)
                    .map_err(anyhow::Error::from)?
                    .into(),
            )
            .await;
        if let Err(e) = sent {
            tracing::warn!(%field_id, error = %e, "could not wake the field's loop");
        }
    }
    Ok((
        StatusCode::CREATED,
        Json(ReadingStored {
            field_id,
            soil_moisture: req.soil_moisture,
            measured_at,
        }),
    )
        .into_response())
}

/// The reading's time, if the value and time are plausible: 0–100 %, not in the future (a minute
/// of clock skew allowed) and at most 7 days old.
fn check_reading(
    moisture: f32,
    measured_at: Option<chrono::DateTime<Utc>>,
    now: chrono::DateTime<Utc>,
) -> Result<chrono::DateTime<Utc>, String> {
    if !(0.0..=100.0).contains(&moisture) {
        return Err("soil_moisture must be a percentage, 0 to 100".into());
    }
    let at = measured_at.unwrap_or(now);
    if at > now + chrono::Duration::minutes(1) {
        return Err("measured_at is in the future".into());
    }
    if at < now - MANUAL_MAX_AGE {
        return Err("measured_at is more than 7 days ago".into());
    }
    Ok(at)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_readings_are_percentages_from_the_last_week() {
        let now = Utc::now();
        assert_eq!(check_reading(22.5, None, now), Ok(now));
        let hour_ago = now - chrono::Duration::hours(1);
        assert_eq!(check_reading(0.0, Some(hour_ago), now), Ok(hour_ago));
        assert!(check_reading(100.0, Some(now + chrono::Duration::seconds(30)), now).is_ok());
        for bad in [-1.0, 100.5, f32::NAN] {
            assert!(check_reading(bad, None, now).is_err(), "{bad}");
        }
        assert!(check_reading(20.0, Some(now + chrono::Duration::minutes(5)), now).is_err());
        assert!(check_reading(20.0, Some(now - chrono::Duration::days(8)), now).is_err());
    }
}
