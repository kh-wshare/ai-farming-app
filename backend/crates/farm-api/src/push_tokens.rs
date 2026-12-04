//! `POST /v1/push-tokens` and `DELETE /v1/push-tokens/{token}` (FR-12): the app registers its FCM
//! token after sign-in and at every start (which renews its 60-day TTL), and removes it on
//! sign-out so the phone stops getting that user's notifications.

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
};
use chrono::Utc;
use serde::Deserialize;

use crate::{
    AppState,
    auth::{AuthUser, Role},
    error::ApiError,
};

const ROLES: &[Role] = &[Role::Farmer, Role::Manager, Role::Agronomist];
/// FCM tokens are about 160 characters; anything this long is not one.
const TOKEN_MAX: usize = 4096;

#[derive(Deserialize)]
pub struct NewToken {
    token: String,
    platform: String,
}

fn invalid(message: &str) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_push_token",
        message,
    )
}

/// A token as FCM issues it: printable ASCII without spaces.
fn check_token(token: &str) -> Result<(), ApiError> {
    let ok = (1..=TOKEN_MAX).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic());
    if ok {
        Ok(())
    } else {
        Err(invalid("token is not a push token"))
    }
}

pub async fn register(
    State(app): State<AppState>,
    user: AuthUser,
    body: Result<Json<NewToken>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    user.require(ROLES)?;
    let Json(req) = body?;
    check_token(&req.token)?;
    if !matches!(req.platform.as_str(), "android" | "ios") {
        return Err(invalid("platform must be android or ios"));
    }
    app.store
        .save_push_token(user.user_id, &req.token, &req.platform, Utc::now())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Removing a token that is not registered is not an error: the result is the same.
pub async fn remove(
    State(app): State<AppState>,
    user: AuthUser,
    Path(token): Path<String>,
) -> Result<StatusCode, ApiError> {
    user.require(ROLES)?;
    check_token(&token)?;
    app.store.remove_push_token(user.user_id, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_printable_ascii_without_spaces() {
        assert!(check_token("dGhpcy1pcy1hLXRva2Vu:APA91bH_x-1").is_ok());
        for bad in ["", "has space", "tab\tin", "ក", &"x".repeat(TOKEN_MAX + 1)] {
            assert!(check_token(bad).is_err(), "{bad:?}");
        }
    }
}
