//! SMS through Twilio's Messages API (FR-12): the notification fallback and sign-in codes.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use farm_common::{SmsConfig, TwilioConfig};
use serde::Deserialize;

use crate::BoxFuture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmsOutcome {
    Sent,
    /// The gateway will not send to this number (invalid, landline, opted out): retrying would
    /// get the same answer.
    Refused(String),
}

pub trait SmsSender: Send + Sync {
    /// `to` in E.164.
    fn send<'a>(&'a self, to: &'a str, body: &'a str) -> BoxFuture<'a, Result<SmsOutcome>>;
}

/// The sender `cfg` asks for.
pub fn sms_sender(cfg: &SmsConfig) -> Result<Arc<dyn SmsSender>> {
    Ok(match cfg {
        SmsConfig::Log => Arc::new(LogSms),
        SmsConfig::Twilio(t) => Arc::new(Twilio::new(t.clone())?),
    })
}

/// Writes messages to the log instead of sending them (`SMS_DELIVERY=log`).
pub struct LogSms;

impl SmsSender for LogSms {
    fn send<'a>(&'a self, to: &'a str, body: &'a str) -> BoxFuture<'a, Result<SmsOutcome>> {
        Box::pin(async move {
            tracing::info!(to, body, "sms (SMS_DELIVERY=log: not sent)");
            Ok(SmsOutcome::Sent)
        })
    }
}

pub struct Twilio {
    cfg: TwilioConfig,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct TwilioError {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    message: String,
}

impl Twilio {
    pub fn new(cfg: TwilioConfig) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { cfg, http })
    }
}

impl SmsSender for Twilio {
    fn send<'a>(&'a self, to: &'a str, body: &'a str) -> BoxFuture<'a, Result<SmsOutcome>> {
        Box::pin(async move {
            let url = format!(
                "{}/2010-04-01/Accounts/{}/Messages.json",
                self.cfg.api_url, self.cfg.account_sid
            );
            // A Messaging Service picks the sender itself (and a local one per country).
            let from = if self.cfg.from.starts_with("MG") {
                "MessagingServiceSid"
            } else {
                "From"
            };
            let res = self
                .http
                .post(url)
                .basic_auth(&self.cfg.account_sid, Some(self.cfg.auth_token.expose()))
                .form(&[("To", to), (from, self.cfg.from.as_str()), ("Body", body)])
                .send()
                .await
                .context("Twilio request failed")?;
            let status = res.status();
            if status.is_success() {
                return Ok(SmsOutcome::Sent);
            }
            let err: Option<TwilioError> = res.json().await.ok();
            let detail = err
                .map(|e| format!("{} {}", e.code.unwrap_or_default(), e.message))
                .unwrap_or_default();
            // 400: Twilio refuses this message (e.g. 21211 invalid number, 21610 opted out).
            // Anything else (401, 429, 5xx) is ours or theirs to fix, and worth a retry later.
            if status == reqwest::StatusCode::BAD_REQUEST {
                Ok(SmsOutcome::Refused(detail))
            } else {
                anyhow::bail!("Twilio answered {status}: {detail}")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::{Router, extract::State, http::HeaderMap, routing::post};
    use farm_common::Secret;

    use super::*;

    type Seen = Arc<Mutex<Vec<(String, String)>>>;

    /// A stand-in for Twilio on a local port: records the request, refuses one number.
    async fn twilio() -> (String, Seen) {
        let seen: Seen = Arc::default();
        let app = Router::new()
            .route(
                "/2010-04-01/Accounts/AC1/Messages.json",
                post(
                    |State(seen): State<Seen>, headers: HeaderMap, body: String| async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_owned();
                        let refused = body.contains("To=%2B10000000000");
                        seen.lock().expect("lock").push((auth, body));
                        if refused {
                            (
                                axum::http::StatusCode::BAD_REQUEST,
                                r#"{"code":21211,"message":"Invalid 'To' Phone Number"}"#,
                            )
                        } else {
                            (axum::http::StatusCode::CREATED, r#"{"sid":"SM1"}"#)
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

    fn sender(api_url: String, from: &str) -> Twilio {
        Twilio::new(TwilioConfig {
            account_sid: "AC1".into(),
            auth_token: Secret::new("tok"),
            from: from.into(),
            api_url,
        })
        .expect("client")
    }

    #[tokio::test]
    async fn sends_through_twilio_and_reports_refused_numbers() {
        let (url, seen) = twilio().await;
        let sms = sender(url.clone(), "+15550001111");
        assert_eq!(
            sms.send("+85512345678", "Water now").await.expect("send"),
            SmsOutcome::Sent
        );
        let refused = sms.send("+10000000000", "x").await.expect("answered");
        assert!(
            matches!(&refused, SmsOutcome::Refused(why) if why.contains("21211")),
            "{refused:?}"
        );
        sender(url, "MG123")
            .send("+85512345678", "x")
            .await
            .expect("send");

        let seen = seen.lock().expect("lock");
        let (auth, body) = &seen[0];
        // Basic auth with the account SID and token: base64("AC1:tok").
        assert_eq!(auth, "Basic QUMxOnRvaw==");
        assert_eq!(body, "To=%2B85512345678&From=%2B15550001111&Body=Water+now");
        assert!(
            seen[2].1.contains("MessagingServiceSid=MG123"),
            "{}",
            seen[2].1
        );
    }

    #[tokio::test]
    async fn a_server_error_is_an_error_not_a_refusal() {
        let sms = sender("http://127.0.0.1:9".into(), "+15550001111");
        assert!(sms.send("+85512345678", "x").await.is_err());
    }
}
