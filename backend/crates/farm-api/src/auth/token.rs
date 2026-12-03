//! Access tokens (JWT, HS256, 15 min) and refresh tokens (random, 30 days, stored hashed).

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{AuthUser, Role};

pub const ACCESS_TTL: Duration = Duration::minutes(15);
pub const REFRESH_TTL: Duration = Duration::days(30);
const ISSUER: &str = "farm-api";

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: Uuid,
    role: Role,
    iss: String,
    iat: i64,
    exp: i64,
}

/// Signs and checks access tokens with one HMAC key.
pub struct TokenKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    validation: Validation,
}

impl TokenKeys {
    pub fn new(secret: &[u8]) -> Self {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_required_spec_claims(&["exp", "iat", "iss", "sub"]);
        validation.leeway = 30;
        Self {
            encoding: EncodingKey::from_secret(secret),
            decoding: DecodingKey::from_secret(secret),
            validation,
        }
    }

    pub fn issue(&self, user_id: Uuid, role: Role, now: DateTime<Utc>) -> Result<String> {
        let claims = Claims {
            sub: user_id,
            role,
            iss: ISSUER.to_owned(),
            iat: now.timestamp(),
            exp: (now + ACCESS_TTL).timestamp(),
        };
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .context("sign access token")
    }

    /// The caller, if `token` is a valid, unexpired access token signed with this key.
    pub fn verify(&self, token: &str) -> Option<AuthUser> {
        jsonwebtoken::decode::<Claims>(token, &self.decoding, &self.validation)
            .ok()
            .map(|t| AuthUser {
                user_id: t.claims.sub,
                role: t.claims.role,
            })
    }
}

/// A new secret token (refresh token, device key): 256 random bits, hex. Store only
/// [`sha256_hex`] of it.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex(&bytes)
}

/// Storage key for a [`random_token`]. A plain hash is enough: the token is random, not guessable.
pub fn sha256_hex(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"test-key-test-key-test-key-test-key";

    #[test]
    fn issued_tokens_verify_and_carry_the_role() {
        let keys = TokenKeys::new(KEY);
        let id = Uuid::new_v4();
        let token = keys.issue(id, Role::Agronomist, Utc::now()).expect("issue");
        assert_eq!(
            keys.verify(&token),
            Some(AuthUser {
                user_id: id,
                role: Role::Agronomist
            })
        );
    }

    #[test]
    fn rejects_expired_foreign_and_tampered_tokens() {
        let keys = TokenKeys::new(KEY);
        let id = Uuid::new_v4();
        let old = keys
            .issue(
                id,
                Role::Farmer,
                Utc::now() - ACCESS_TTL - Duration::minutes(2),
            )
            .expect("issue");
        assert_eq!(keys.verify(&old), None, "expired");

        let other = TokenKeys::new(b"another-key-another-key-another-key");
        let foreign = other.issue(id, Role::Admin, Utc::now()).expect("issue");
        assert_eq!(keys.verify(&foreign), None, "signed with another key");

        let token = keys.issue(id, Role::Farmer, Utc::now()).expect("issue");
        let mut parts: Vec<&str> = token.split('.').collect();
        let forged_claims = token_part(&serde_json::json!({
            "sub": id, "role": "admin", "iss": ISSUER,
            "iat": Utc::now().timestamp(), "exp": (Utc::now() + ACCESS_TTL).timestamp(),
        }));
        parts[1] = &forged_claims;
        assert_eq!(keys.verify(&parts.join(".")), None, "claims changed");

        let none_alg = format!(
            "{}.{}.",
            token_part(&serde_json::json!({"alg": "none", "typ": "JWT"})),
            forged_claims
        );
        assert_eq!(keys.verify(&none_alg), None, "alg none");
        assert_eq!(keys.verify("not-a-jwt"), None);
    }

    fn token_part(v: &serde_json::Value) -> String {
        // base64url without padding, as JWT uses.
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bytes = v.to_string().into_bytes();
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..=chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        out
    }

    #[test]
    fn refresh_tokens_are_random_and_hashed() {
        let (a, b) = (random_token(), random_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(sha256_hex(&a), sha256_hex(&a));
        assert_ne!(sha256_hex(&a), a);
    }

    #[test]
    fn hex_round_trips() {
        let bytes = [0u8, 1, 0xab, 0xff];
        assert_eq!(hex(&bytes), "0001abff");
        assert_eq!(unhex("0001abff").as_deref(), Some(&bytes[..]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }
}
