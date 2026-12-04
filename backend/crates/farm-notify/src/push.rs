//! Push notifications through Firebase Cloud Messaging, HTTP v1 API (FR-12).
//!
//! FCM takes an OAuth access token for the Firebase service account. The token comes from
//! Google's token endpoint in exchange for a JWT signed (RS256) with the account's private key;
//! it is kept until 5 minutes before it expires.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use farm_common::{FcmConfig, PushConfig};
use ring::{
    rand::SystemRandom,
    signature::{RSA_PKCS1_SHA256, RsaKeyPair},
};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::BoxFuture;

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// The app was uninstalled or the token replaced: forget the token.
    Unregistered,
}

pub trait PushSender: Send + Sync {
    fn send<'a>(
        &'a self,
        token: &'a str,
        title: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<PushOutcome>>;
}

/// The sender `cfg` asks for.
pub fn push_sender(cfg: &PushConfig) -> Result<Arc<dyn PushSender>> {
    Ok(match cfg {
        PushConfig::Log => Arc::new(LogPush),
        PushConfig::Fcm(fcm) => Arc::new(Fcm::new(fcm)?),
    })
}

/// Writes push notifications to the log instead of sending them (`PUSH_DELIVERY=log`).
pub struct LogPush;

impl PushSender for LogPush {
    fn send<'a>(
        &'a self,
        _token: &'a str,
        title: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<PushOutcome>> {
        Box::pin(async move {
            tracing::info!(title, body, "push (PUSH_DELIVERY=log: not sent)");
            Ok(PushOutcome::Sent)
        })
    }
}

/// The fields of a service-account key file that FCM needs.
#[derive(Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key: String,
    #[serde(default = "default_token_uri")]
    token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".into()
}

#[derive(Deserialize)]
struct AccessToken {
    access_token: String,
    expires_in: u64,
}

pub struct Fcm {
    project_id: String,
    client_email: String,
    token_uri: String,
    key: RsaKeyPair,
    api_url: String,
    http: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
}

impl Fcm {
    pub fn new(cfg: &FcmConfig) -> Result<Self> {
        let account: ServiceAccount = serde_json::from_str(cfg.credentials.expose())
            .context("FCM_CREDENTIALS_FILE is not a service-account JSON key")?;
        let key = pkcs8_key(&account.private_key)
            .context("FCM_CREDENTIALS_FILE: private_key is not an RSA key in PKCS#8 PEM")?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            project_id: account.project_id,
            client_email: account.client_email,
            token_uri: account.token_uri,
            key,
            api_url: cfg.api_url.clone(),
            http,
            token: Mutex::new(None),
        })
    }

    /// The signed JWT that is exchanged for an access token.
    fn assertion(&self, now_secs: u64) -> Result<String> {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&serde_json::json!({
            "iss": self.client_email,
            "scope": SCOPE,
            "aud": self.token_uri,
            "iat": now_secs,
            "exp": now_secs + 3600,
        }))?);
        let signed = format!("{header}.{claims}");
        let mut sig = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signed.as_bytes(),
                &mut sig,
            )
            .map_err(|_| anyhow::anyhow!("cannot sign the FCM token request"))?;
        Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(sig)))
    }

    async fn access_token(&self) -> Result<String> {
        let mut cached = self.token.lock().await;
        if let Some((token, expires)) = cached.as_ref()
            && Instant::now() + Duration::from_secs(300) < *expires
        {
            return Ok(token.clone());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let res = self
            .http
            .post(&self.token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", self.assertion(now)?.as_str()),
            ])
            .send()
            .await
            .context("Google token request failed")?;
        let status = res.status();
        if !status.is_success() {
            anyhow::bail!(
                "Google token endpoint answered {status}: {}",
                res.text().await.unwrap_or_default()
            );
        }
        let token: AccessToken = res.json().await.context("Google token answer")?;
        let expires = Instant::now() + Duration::from_secs(token.expires_in);
        *cached = Some((token.access_token.clone(), expires));
        Ok(token.access_token)
    }
}

impl PushSender for Fcm {
    fn send<'a>(
        &'a self,
        token: &'a str,
        title: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<PushOutcome>> {
        Box::pin(async move {
            let access = self.access_token().await?;
            let url = format!(
                "{}/v1/projects/{}/messages:send",
                self.api_url, self.project_id
            );
            let message = serde_json::json!({
                "message": {
                    "token": token,
                    "notification": { "title": title, "body": body },
                    "android": { "priority": "high" },
                }
            });
            let res = self
                .http
                .post(url)
                .bearer_auth(access)
                .json(&message)
                .send()
                .await
                .context("FCM request failed")?;
            let status = res.status();
            if status.is_success() {
                return Ok(PushOutcome::Sent);
            }
            let text = res.text().await.unwrap_or_default();
            if status == reqwest::StatusCode::NOT_FOUND || text.contains("UNREGISTERED") {
                return Ok(PushOutcome::Unregistered);
            }
            if status == reqwest::StatusCode::UNAUTHORIZED {
                // Revoked or rotated: fetch a new access token next time.
                *self.token.lock().await = None;
            }
            anyhow::bail!("FCM answered {status}: {text}")
        })
    }
}

/// An RSA key from a PKCS#8 PEM block (`-----BEGIN PRIVATE KEY-----`).
fn pkcs8_key(pem: &str) -> Result<RsaKeyPair> {
    let b64: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .flat_map(|l| l.trim().chars())
        .collect();
    let der = STANDARD.decode(b64)?;
    RsaKeyPair::from_pkcs8(&der).map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use axum::{
        Router,
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use farm_common::Secret;
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    use super::*;

    const KEY: &str = include_str!("../tests/fixtures/test-only-rsa.pem");

    #[derive(Default)]
    struct Seen {
        assertions: Vec<String>,
        sends: Vec<(String, serde_json::Value)>,
    }
    type Shared = Arc<StdMutex<Seen>>;

    /// Google's token endpoint and FCM on a local port. Token "gone" is unregistered.
    async fn google() -> (String, Shared) {
        let seen: Shared = Arc::default();
        let app = Router::new()
            .route(
                "/token",
                post(|State(seen): State<Shared>, body: String| async move {
                    let assertion = body
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("assertion="))
                        .unwrap_or_default()
                        .to_owned();
                    seen.lock().expect("lock").assertions.push(assertion);
                    r#"{"access_token":"ya29.test","expires_in":3600,"token_type":"Bearer"}"#
                }),
            )
            .route(
                "/v1/projects/farm-test/messages:send",
                post(
                    |State(seen): State<Shared>,
                     headers: HeaderMap,
                     axum::Json(msg): axum::Json<serde_json::Value>| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_owned();
                        let gone = msg["message"]["token"] == "gone";
                        seen.lock().expect("lock").sends.push((auth, msg));
                        if gone {
                            (
                                StatusCode::NOT_FOUND,
                                r#"{"error":{"status":"NOT_FOUND","details":[{"errorCode":"UNREGISTERED"}]}}"#,
                            )
                        } else {
                            (StatusCode::OK, r#"{"name":"projects/farm-test/messages/1"}"#)
                        }
                    },
                ),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move { axum::serve(listener, app).await });
        (url, seen)
    }

    fn fcm(url: &str) -> Fcm {
        let account = serde_json::json!({
            "type": "service_account",
            "project_id": "farm-test",
            "client_email": "push@farm-test.iam.gserviceaccount.com",
            "private_key": KEY,
            "token_uri": format!("{url}/token"),
        });
        Fcm::new(&FcmConfig {
            credentials: Secret::new(account.to_string()),
            api_url: url.to_owned(),
        })
        .expect("fcm")
    }

    #[tokio::test]
    async fn sends_with_a_signed_service_account_token() {
        let (url, seen) = google().await;
        let fcm = fcm(&url);
        for _ in 0..2 {
            assert_eq!(
                fcm.send("tok-1", "Water now", "Soil is dry")
                    .await
                    .expect("send"),
                PushOutcome::Sent
            );
        }
        assert_eq!(
            fcm.send("gone", "t", "b").await.expect("answered"),
            PushOutcome::Unregistered
        );

        let seen = seen.lock().expect("lock");
        assert_eq!(seen.assertions.len(), 1, "the access token is reused");
        let (auth, msg) = &seen.sends[0];
        assert_eq!(auth, "Bearer ya29.test");
        assert_eq!(msg["message"]["token"], "tok-1");
        assert_eq!(msg["message"]["notification"]["title"], "Water now");

        // The assertion is an RS256 JWT for the account, verifiable with its public key.
        let jwt = &seen.assertions[0];
        let (signed, sig) = jwt.rsplit_once('.').expect("three parts");
        let claims: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(signed.split('.').nth(1).expect("claims"))
                .expect("base64"),
        )
        .expect("json");
        assert_eq!(claims["iss"], "push@farm-test.iam.gserviceaccount.com");
        assert_eq!(claims["scope"], SCOPE);
        assert_eq!(claims["aud"], format!("{url}/token"));
        let public = fcm.key.public().as_ref().to_vec();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public)
            .verify(
                signed.as_bytes(),
                &URL_SAFE_NO_PAD.decode(sig).expect("signature"),
            )
            .expect("valid signature");
    }

    #[test]
    fn a_bad_key_file_is_a_clear_error() {
        let bad = |credentials: &str| {
            Fcm::new(&FcmConfig {
                credentials: Secret::new(credentials),
                api_url: "http://x".into(),
            })
            .err()
            .map(|e| format!("{e:#}"))
            .unwrap_or_default()
        };
        assert!(bad("not json").contains("service-account JSON"));
        let no_key = r#"{"project_id":"p","client_email":"e","private_key":"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"}"#;
        assert!(bad(no_key).contains("PKCS#8"));
    }
}
