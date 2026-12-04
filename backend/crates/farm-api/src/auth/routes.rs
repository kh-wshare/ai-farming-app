//! `POST /v1/auth/otp`, `/v1/auth/verify` and `/v1/auth/refresh`.

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use farm_common::OtpDelivery;
use serde::{Deserialize, Serialize};

use super::{
    otp::{self, CODE_TTL, MAX_ATTEMPTS, RESEND_AFTER},
    store::User,
    token::{ACCESS_TTL, REFRESH_TTL, random_token, sha256_hex},
};
use crate::{AppState, error::ApiError};

#[derive(Deserialize)]
pub struct CodeRequest {
    phone: String,
}

#[derive(Serialize)]
pub struct CodeSent {
    resend_after_secs: i64,
}

#[derive(Deserialize)]
pub struct VerifyRequest {
    phone: String,
    code: String,
    /// Used only when this sign-in creates the account.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    lang: Option<String>,
}

#[derive(Deserialize)]
pub struct RefreshRequest {
    refresh_token: String,
}

#[derive(Serialize)]
pub struct Session {
    access_token: String,
    token_type: &'static str,
    /// Seconds until `access_token` expires.
    expires_in: i64,
    refresh_token: String,
    user: User,
}

fn count(route: &'static str, result: &'static str) {
    metrics::counter!("auth_requests_total", "route" => route, "result" => result).increment(1);
}

fn invalid_phone() -> ApiError {
    count("otp", "invalid_phone");
    ApiError::bad_request(
        "invalid_phone",
        "Enter the phone number with its country code, e.g. +855 12 345 678",
    )
}

/// Seconds from `now` until `until`, at least 1 (a TTL of 0 means "no TTL" in CQL).
fn secs_until(until: DateTime<Utc>, now: DateTime<Utc>) -> i32 {
    i32::try_from((until - now).num_seconds()).map_or(i32::MAX, |s| s.max(1))
}

pub async fn request_code(
    State(app): State<AppState>,
    body: Result<Json<CodeRequest>, JsonRejection>,
) -> Result<Json<CodeSent>, ApiError> {
    let Json(req) = body?;
    let phone = otp::normalize_phone(&req.phone).ok_or_else(invalid_phone)?;
    let auth = &app.auth;
    let now = Utc::now();

    if auth.delivery == OtpDelivery::Disabled {
        count("otp", "unavailable");
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sms_unavailable",
            "Sign-in by SMS is not available yet",
        ));
    }

    let previous = auth.store.code(&phone).await?;
    if let Some(sent_at) = previous.as_ref().and_then(|p| p.sent_at) {
        let wait = (sent_at + RESEND_AFTER - now).num_seconds();
        if wait > 0 {
            count("otp", "too_soon");
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "resend_too_soon",
                format!("Wait {wait} s before asking for another code"),
            ));
        }
    }

    // Expiry, single use and the attempt limit still apply to the fixed test code.
    let code = match &auth.test_login {
        Some((test_phones, test_code)) if test_phones.contains(&phone) => test_code.clone(),
        _ => otp::new_code(),
    };
    let stored = auth
        .store
        .put_code(
            &phone,
            &auth.codes.hash(&phone, &code),
            now,
            secs_until(now + CODE_TTL, now),
            previous.as_ref(),
        )
        .await?;
    if !stored {
        // Another request for this phone got in first, and sent its own code.
        count("otp", "too_soon");
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "resend_too_soon",
            "A code was just sent. Wait a minute before asking again",
        ));
    }
    if !otp::deliver(auth.delivery, auth.sms.as_ref(), &phone, &code).await? {
        return Err(ApiError::bad_request(
            "phone_unreachable",
            "This number cannot receive text messages",
        ));
    }
    count("otp", "sent");
    Ok(Json(CodeSent {
        resend_after_secs: RESEND_AFTER.num_seconds(),
    }))
}

pub async fn verify(
    State(app): State<AppState>,
    body: Result<Json<VerifyRequest>, JsonRejection>,
) -> Result<Json<Session>, ApiError> {
    let Json(req) = body?;
    let phone = otp::normalize_phone(&req.phone).ok_or_else(invalid_phone)?;
    let code = req.code.trim();
    let auth = &app.auth;
    let now = Utc::now();

    let wrong = |result: &'static str, code: &'static str, message: &str| {
        count("verify", result);
        ApiError::bad_request(code, message)
    };
    let expired = || {
        wrong(
            "expired",
            "code_expired",
            "This code has expired. Ask for a new one",
        )
    };

    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(wrong("invalid_code", "invalid_code", "Wrong code"));
    }
    let Some(stored) = auth.store.code(&phone).await? else {
        return Err(expired());
    };
    let (Some(hash), Some(sent_at)) = (stored.code_hash.as_deref(), stored.sent_at) else {
        return Err(expired());
    };
    let expires_at = sent_at + CODE_TTL;
    if expires_at <= now {
        return Err(expired());
    }
    let attempts = stored.attempts.unwrap_or(0);
    if attempts >= MAX_ATTEMPTS {
        return Err(wrong(
            "too_many_attempts",
            "too_many_attempts",
            "Too many wrong codes. Ask for a new one",
        ));
    }
    // Count the guess before checking it, so parallel guesses cannot share one attempt.
    if !auth
        .store
        .count_attempt(&phone, stored.attempts, secs_until(expires_at, now))
        .await?
    {
        count("verify", "conflict");
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "try_again",
            "Another sign-in is in progress. Try again",
        ));
    }
    if !auth.codes.verify(&phone, code, hash) {
        let left = MAX_ATTEMPTS - attempts - 1;
        let message = if left > 0 {
            "Wrong code".to_owned()
        } else {
            "Wrong code. Ask for a new one".to_owned()
        };
        return Err(wrong("invalid_code", "invalid_code", &message));
    }
    if !auth.store.take_code(&phone, hash).await? {
        // Used by a parallel request, or replaced by a new code.
        return Err(expired());
    }

    let name = req.name.as_deref().map(str::trim).unwrap_or_default();
    let name: String = name.chars().take(80).collect();
    let lang = req
        .lang
        .as_deref()
        .filter(|l| is_lang_tag(l))
        .unwrap_or("en");
    let user = auth.store.user_for_phone(&phone, &name, lang, now).await?;
    count("verify", "ok");
    Ok(Json(new_session(&app, user, now).await?))
}

pub async fn refresh(
    State(app): State<AppState>,
    body: Result<Json<RefreshRequest>, JsonRejection>,
) -> Result<Json<Session>, ApiError> {
    let Json(req) = body?;
    let now = Utc::now();
    let invalid = || {
        count("refresh", "invalid");
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid_refresh_token",
            "Sign in again",
        )
    };
    let hash = sha256_hex(req.refresh_token.trim());
    let Some(user_id) = app.auth.store.take_refresh(&hash, now).await? else {
        return Err(invalid());
    };
    // Read the account again, so a role change applies at the next refresh.
    let Some(user) = app.auth.store.user(user_id).await? else {
        return Err(invalid());
    };
    count("refresh", "ok");
    Ok(Json(new_session(&app, user, now).await?))
}

async fn new_session(app: &AppState, user: User, now: DateTime<Utc>) -> Result<Session, ApiError> {
    let access_token = app.auth.tokens.issue(user.user_id, user.role, now)?;
    let refresh_token = random_token();
    app.auth
        .store
        .put_refresh(
            &sha256_hex(&refresh_token),
            user.user_id,
            now,
            now + REFRESH_TTL,
        )
        .await?;
    Ok(Session {
        access_token,
        token_type: "Bearer",
        expires_in: ACCESS_TTL.num_seconds(),
        refresh_token,
        user,
    })
}

/// A short language tag such as `en`, `km` or `pt-BR`.
fn is_lang_tag(s: &str) -> bool {
    (2..=10).contains(&s.len())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}
