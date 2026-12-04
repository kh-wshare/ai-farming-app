//! Accounts and sign-in (FR-01, tech spec §10).
//!
//! * Phone + SMS code: `POST /v1/auth/otp` sends a 6-digit code, `POST /v1/auth/verify` checks it
//!   and creates the account on first sign-in (role `farmer`). Other roles are granted by an admin.
//! * Sessions: a 15-minute JWT access token (HS256) and a 30-day refresh token. Refresh tokens are
//!   single use: `POST /v1/auth/refresh` consumes one and returns a new pair.
//! * Every route outside the public group in `router()` sits behind [`require_auth`], so a handler cannot be
//!   reached without a valid token even if it forgets to check. Handlers then check the role with
//!   [`AuthUser::require`] and scope data to the token's user, never to an id in the request.

pub mod otp;
pub mod routes;
pub mod store;
pub mod token;

use std::{fmt, str::FromStr, sync::Arc, time::Duration};

use anyhow::Result;
use axum::{
    extract::{FromRequestParts, Request, State},
    http::{header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use farm_common::{AuthConfig, OtpDelivery, Store, model::FieldState};
use farm_notify::SmsSender;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{AppState, error::ApiError};

/// Everything sign-in needs, shared by the handlers.
pub struct Auth {
    pub tokens: token::TokenKeys,
    pub codes: otp::CodeHasher,
    pub store: store::AuthStore,
    pub delivery: OtpDelivery,
    /// The SMS gateway, for `OTP_DELIVERY=sms`.
    pub sms: Arc<dyn SmsSender>,
    /// Local only: `(phones in E.164, code)`; these phones always get this code (`OTP_TEST_PHONE`).
    pub test_login: Option<(Vec<String>, String)>,
}

impl Auth {
    pub async fn new(
        cfg: &AuthConfig,
        sms: Arc<dyn SmsSender>,
        db: &Store,
        timeout: Duration,
    ) -> Result<Self> {
        let secret: Vec<u8> = match &cfg.jwt_secret {
            Some(s) => s.expose().as_bytes().to_vec(),
            None => {
                // Only reachable locally: AuthConfig requires JWT_SECRET elsewhere.
                tracing::warn!("JWT_SECRET is not set: using a random key until farm-api stops");
                let mut key = vec![0u8; 32];
                rand::rng().fill_bytes(&mut key);
                key
            }
        };
        let test_login = match &cfg.test_login {
            Some(t) => {
                let mut phones = Vec::new();
                for raw in t.phone.split(',') {
                    let Some(phone) = otp::normalize_phone(raw) else {
                        anyhow::bail!(
                            "OTP_TEST_PHONE must be phone numbers in international format, comma-separated, e.g. +85512345678,+15555550101"
                        );
                    };
                    tracing::warn!(%phone, "OTP_TEST_PHONE: this phone always gets OTP_TEST_CODE (local only)");
                    phones.push(phone);
                }
                Some((phones, t.code.clone()))
            }
            None => None,
        };
        Ok(Self {
            tokens: token::TokenKeys::new(&secret),
            codes: otp::CodeHasher::new(&secret),
            store: store::AuthStore::prepare(db.session().clone(), timeout).await?,
            delivery: cfg.otp_delivery,
            sms,
            test_login,
        })
    }

    /// Whether `user` may see a field: its farmer (or manager), or an agronomist who advises its
    /// farm. Admins use admin routes, not farmer data.
    pub async fn can_see_field(&self, user: &AuthUser, field: &FieldState) -> Result<bool> {
        Ok(match user.role {
            // TODO(FR-02): managers see the farms they manage, once farms have managers.
            Role::Farmer | Role::Manager => field.farmer_id == Some(user.user_id),
            Role::Agronomist => match field.farm_id {
                Some(farm_id) => self.store.advises(user.user_id, farm_id).await?,
                None => false,
            },
            Role::Admin => false,
        })
    }
}

/// Account roles (requirements §2, tech spec §6.2 "Roles" column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Farmer,
    Manager,
    Agronomist,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Farmer => "farmer",
            Self::Manager => "manager",
            Self::Agronomist => "agronomist",
            Self::Admin => "admin",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "farmer" => Ok(Self::Farmer),
            "manager" => Ok(Self::Manager),
            "agronomist" => Ok(Self::Agronomist),
            "admin" => Ok(Self::Admin),
            other => anyhow::bail!("unknown role {other:?}"),
        }
    }
}

/// The caller, from a verified access token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub role: Role,
}

impl AuthUser {
    /// 403 unless the caller has one of `roles`.
    pub fn require(&self, roles: &[Role]) -> Result<(), ApiError> {
        if roles.contains(&self.role) {
            Ok(())
        } else {
            Err(ApiError::forbidden())
        }
    }
}

/// Set by [`require_auth`]. On a route without that layer, every request is refused.
impl<S: Send + Sync> FromRequestParts<S> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthUser>()
            .copied()
            .ok_or_else(ApiError::unauthorized)
    }
}

/// Middleware: 401 unless the request has `Authorization: Bearer <valid access token>`.
pub async fn require_auth(State(app): State<AppState>, mut req: Request, next: Next) -> Response {
    let user = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|t| app.auth.tokens.verify(t.trim()));
    match user {
        Some(user) => {
            req.extensions_mut().insert(user);
            next.run(req).await
        }
        None => ApiError::unauthorized().into_response(),
    }
}
