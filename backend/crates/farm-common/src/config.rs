//! Typed configuration, read from environment variables once at startup.
//!
//! * Every service calls [`Config::from_env`] first. A bad or missing value stops the service
//!   with one error that lists *every* problem, before it touches a database or broker.
//! * `APP_ENV` picks the rules. `local` (the default) fills in the docker-compose addresses and
//!   runs without credentials. `staging` and `production` have no address defaults and require
//!   credentials for ScyllaDB and for each broker the service declares in [`Uses`], so a service
//!   is never handed a secret it does not need.
//! * A secret is read from `NAME` or, outside local, preferably from `NAME_FILE`: a path to a file
//!   holding the value, which is how the secret manager delivers it. Secrets are wrapped in
//!   [`Secret`], whose `Debug` output is redacted, so logging a `Config` never leaks one.
//!
//! The full variable list and the secret-manager setup are in `docs/config-and-secrets.md`.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    str::FromStr,
    time::Duration,
};

use anyhow::{Result, bail};

/// Deployment environment (tech spec §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    Local,
    Staging,
    Production,
}

impl AppEnv {
    pub fn is_local(self) -> bool {
        self == Self::Local
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }
}

impl fmt::Display for AppEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppEnv {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "local" => Ok(Self::Local),
            "staging" => Ok(Self::Staging),
            "production" => Ok(Self::Production),
            other => Err(format!(
                "expected local, staging or production, got {other:?}"
            )),
        }
    }
}

/// A secret value. `Debug` prints `[redacted]`; call [`Secret::expose`] only where the value is
/// handed to a client library, never to format it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// The brokers a service talks to, besides ScyllaDB (which every service uses). Outside local,
/// a broker's address and credentials are required only when the service uses it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Uses {
    pub mqtt: bool,
    pub nats: bool,
}

/// Username and password for ScyllaDB or the MQTT broker.
#[derive(Debug, Clone)]
pub struct Credentials {
    pub username: String,
    pub password: Secret,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub app_env: AppEnv,
    /// Comma-separated ScyllaDB contact points, e.g. `127.0.0.1:9042`.
    pub scylla_nodes: Vec<String>,
    pub scylla_keyspace: String,
    /// `SCYLLA_USERNAME` + `SCYLLA_PASSWORD`. Required outside local.
    pub scylla_auth: Option<Credentials>,
    /// Per-request timeout for database queries.
    pub db_timeout: Duration,
    /// Maximum in-flight DB queries per worker (back-pressure, tech spec §3.4).
    pub db_max_in_flight: usize,
    pub mqtt_host: String,
    pub mqtt_port: u16,
    /// `MQTT_USERNAME` + `MQTT_PASSWORD`: the service's own broker account. Required outside
    /// local when [`Uses::mqtt`].
    pub mqtt_auth: Option<Credentials>,
    pub nats_url: String,
    /// NATS `.creds` file (user JWT + NKey seed). Required outside local when [`Uses::nats`].
    pub nats_creds_file: Option<PathBuf>,
    pub http_addr: SocketAddr,
    pub metrics_addr: SocketAddr,
}

impl Config {
    pub fn from_env(uses: Uses) -> Result<Self> {
        Self::from_lookup(uses, env_lookup)
    }

    /// Same as [`Config::from_env`], reading variables through `lookup` (used by tests).
    pub fn from_lookup(uses: Uses, lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let remote = !r.env.is_local();

        let scylla_nodes: Vec<String> = r
            .address("SCYLLA_NODES", "127.0.0.1:9042")
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let scylla_keyspace = r.get("SCYLLA_KEYSPACE").unwrap_or_else(|| "farm".into());
        let scylla_auth = r.credentials("SCYLLA", "ScyllaDB");
        let db_timeout = Duration::from_millis(r.parse("DB_TIMEOUT_MS", 200));
        let db_max_in_flight = r.parse("DB_MAX_IN_FLIGHT", 256);

        r.strict = remote && uses.mqtt;
        let mqtt_host = r.address("MQTT_HOST", "127.0.0.1");
        let mqtt_port = r.parse("MQTT_PORT", 1883);
        let mqtt_auth = r.credentials("MQTT", "MQTT broker");

        r.strict = remote && uses.nats;
        let nats_url = r.address("NATS_URL", "nats://127.0.0.1:4222");
        let nats_creds_file = r.nats_creds_file();
        r.strict = remote;

        let cfg = Self {
            app_env: r.env,
            scylla_nodes,
            scylla_keyspace,
            scylla_auth,
            db_timeout,
            db_max_in_flight,
            mqtt_host,
            mqtt_port,
            mqtt_auth,
            nats_url,
            nats_creds_file,
            http_addr: r.parse("HTTP_ADDR", any_addr(8080)),
            metrics_addr: r.parse("METRICS_ADDR", any_addr(9100)),
        };

        if cfg.scylla_nodes.is_empty() && r.get("SCYLLA_NODES").is_some() {
            r.fail("SCYLLA_NODES has no contact points".into());
        }
        if !is_cql_identifier(&cfg.scylla_keyspace) {
            r.fail(format!(
                "SCYLLA_KEYSPACE={:?} is not a valid keyspace name (letters, digits, _; at most 48)",
                cfg.scylla_keyspace
            ));
        }
        if cfg.db_timeout.is_zero() {
            r.fail("DB_TIMEOUT_MS must be greater than 0".into());
        }
        if cfg.db_max_in_flight == 0 {
            r.fail("DB_MAX_IN_FLIGHT must be greater than 0".into());
        }

        r.finish()?;
        Ok(cfg)
    }
}

/// farm-engine's identity in the worker set (tech spec §3.2). Kept apart from [`Config`]
/// because only the engine needs it.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub worker_id: String,
    pub workers: Vec<String>,
}

impl WorkerConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`WorkerConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        // Outside local a default id is dangerous: every pod would call itself engine-0 and
        // run every field's loop.
        let worker_id = r.address("WORKER_ID", "engine-0");
        let workers: Vec<String> = match r.get("WORKERS") {
            Some(list) => list
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
            None => vec![worker_id.clone()],
        };
        if !worker_id.is_empty() && !workers.contains(&worker_id) {
            r.fail(format!(
                "WORKERS must include this worker's WORKER_ID {worker_id:?}"
            ));
        }
        r.finish()?;
        Ok(Self { worker_id, workers })
    }
}

/// How sign-in codes reach the farmer (FR-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtpDelivery {
    /// Write the code to farm-api's log. Local and staging only: never in production.
    Log,
    /// Send it by SMS through the gateway in [`SmsConfig`].
    Sms,
    /// No delivery: `POST /v1/auth/otp` answers 503. The production default, until `sms` is set.
    Disabled,
}

impl FromStr for OtpDelivery {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "log" => Ok(Self::Log),
            "sms" => Ok(Self::Sms),
            "disabled" => Ok(Self::Disabled),
            other => Err(format!("expected log, sms or disabled, got {other:?}")),
        }
    }
}

/// farm-api's sign-in settings. Kept apart from [`Config`] because only the API needs them.
#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// `JWT_SECRET[_FILE]`: HMAC key for access tokens and sign-in code hashes, at least 32
    /// bytes. Required outside local. Unset locally: farm-api makes a random key at startup,
    /// so tokens stop working when it restarts.
    pub jwt_secret: Option<Secret>,
    /// `OTP_DELIVERY`: `log` (default locally and in staging) or `disabled` (default in
    /// production, where `log` is refused).
    pub otp_delivery: OtpDelivery,
    /// `OTP_TEST_PHONE` + `OTP_TEST_CODE`: phones (comma-separated) that always get this code
    /// instead of a random one, for trying sign-in without reading logs. Local only: refused unless
    /// `APP_ENV=local`, because a fixed code is a way into that account.
    pub test_login: Option<TestLogin>,
}

/// Phones whose sign-in code is fixed (local development only).
#[derive(Clone)]
pub struct TestLogin {
    /// As written in the setting, comma-separated; farm-api checks each is a phone number in
    /// E.164.
    pub phone: String,
    pub code: String,
}

impl std::fmt::Debug for TestLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestLogin")
            .field("phone", &self.phone)
            .field("code", &"[redacted]")
            .finish()
    }
}

/// Shortest accepted `JWT_SECRET`, in bytes (HS256 wants a key at least as long as its hash).
pub const MIN_JWT_SECRET_LEN: usize = 32;

impl AuthConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`AuthConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let jwt_secret = r.secret("JWT_SECRET");
        match &jwt_secret {
            Some(s) if s.expose().len() < MIN_JWT_SECRET_LEN => r.fail(format!(
                "JWT_SECRET must be at least {MIN_JWT_SECRET_LEN} bytes (e.g. `openssl rand -base64 48`)"
            )),
            None if r.strict => r.fail(format!(
                "JWT_SECRET is required when APP_ENV={}: set JWT_SECRET_FILE",
                r.env
            )),
            _ => {}
        }
        let production = r.env == AppEnv::Production;
        let default = if production {
            OtpDelivery::Disabled
        } else {
            OtpDelivery::Log
        };
        let otp_delivery = r.parse("OTP_DELIVERY", default);
        if production && otp_delivery == OtpDelivery::Log {
            r.fail("OTP_DELIVERY=log would write sign-in codes to production logs".into());
        }
        let test_login = match (r.get("OTP_TEST_PHONE"), r.get("OTP_TEST_CODE")) {
            (None, None) => None,
            (Some(_), Some(_)) if !r.env.is_local() => {
                r.fail(format!(
                    "OTP_TEST_PHONE / OTP_TEST_CODE are for local development only, not APP_ENV={}",
                    r.env
                ));
                None
            }
            (Some(phone), Some(code)) => {
                if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                    r.fail("OTP_TEST_CODE must be 6 digits".into());
                }
                Some(TestLogin { phone, code })
            }
            _ => {
                r.fail("set both OTP_TEST_PHONE and OTP_TEST_CODE, or neither".into());
                None
            }
        };
        r.finish()?;
        Ok(Self {
            jwt_secret,
            otp_delivery,
            test_login,
        })
    }
}

/// Open-Meteo's free API (non-commercial use only) and its paid API (needs a key).
pub const OPEN_METEO_FREE_URL: &str = "https://api.open-meteo.com/v1/forecast";
pub const OPEN_METEO_PAID_URL: &str = "https://customer-api.open-meteo.com/v1/forecast";

/// The weather puller's settings (FR-05). Kept apart from [`Config`] because only it needs them.
#[derive(Debug, Clone)]
pub struct WeatherConfig {
    /// `WEATHER_API_URL`: the Open-Meteo forecast endpoint. Defaults to the paid API when a key
    /// is set, else the free one.
    pub api_url: String,
    /// `WEATHER_API_KEY[_FILE]`: Open-Meteo API key. Required in production: the free API's terms
    /// allow non-commercial use only.
    pub api_key: Option<Secret>,
    /// `WEATHER_INTERVAL_SECS`: time between pulls, at least 60 s. Default 3600 (hourly).
    pub interval: Duration,
}

impl WeatherConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`WeatherConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let api_key = r.secret("WEATHER_API_KEY");
        if api_key.is_none() && r.env == AppEnv::Production {
            r.fail(
                "WEATHER_API_KEY is required when APP_ENV=production (Open-Meteo's free API is \
                 non-commercial only): set WEATHER_API_KEY_FILE"
                    .into(),
            );
        }
        let default_url = if api_key.is_some() {
            OPEN_METEO_PAID_URL
        } else {
            OPEN_METEO_FREE_URL
        };
        let api_url = r
            .get("WEATHER_API_URL")
            .unwrap_or_else(|| default_url.to_owned());
        if !(api_url.starts_with("https://") || api_url.starts_with("http://")) {
            r.fail(format!("WEATHER_API_URL={api_url:?} is not an http(s) URL"));
        }
        let secs: u64 = r.parse("WEATHER_INTERVAL_SECS", 3600);
        if secs < 60 {
            r.fail("WEATHER_INTERVAL_SECS must be at least 60".into());
        }
        r.finish()?;
        Ok(Self {
            api_url,
            api_key,
            interval: Duration::from_secs(secs),
        })
    }
}

pub const TWILIO_API_URL: &str = "https://api.twilio.com";
pub const FCM_API_URL: &str = "https://fcm.googleapis.com";

/// The SMS gateway (FR-12): sign-in codes and the notification fallback.
#[derive(Debug, Clone)]
pub enum SmsConfig {
    /// Write messages to the log instead of sending them. Not allowed in production.
    Log,
    Twilio(TwilioConfig),
}

/// `SMS_DELIVERY=twilio`.
#[derive(Debug, Clone)]
pub struct TwilioConfig {
    /// `TWILIO_ACCOUNT_SID` (`AC…`).
    pub account_sid: String,
    /// `TWILIO_AUTH_TOKEN[_FILE]`.
    pub auth_token: Secret,
    /// `TWILIO_FROM`: the sender, a number in E.164 or a Messaging Service SID (`MG…`).
    pub from: String,
    /// `TWILIO_API_URL`: default `https://api.twilio.com`; tests point it at a local server.
    pub api_url: String,
}

/// Push notifications (FR-12).
#[derive(Debug, Clone)]
pub enum PushConfig {
    /// Write notifications to the log instead of sending them. Not allowed in production.
    Log,
    Fcm(FcmConfig),
}

/// `PUSH_DELIVERY=fcm`: Firebase Cloud Messaging, HTTP v1 API.
#[derive(Debug, Clone)]
pub struct FcmConfig {
    /// `FCM_CREDENTIALS_FILE`: the Firebase service account's JSON key (project id, client email,
    /// private key).
    pub credentials: Secret,
    /// `FCM_API_URL`: default `https://fcm.googleapis.com`; tests point it at a local server.
    pub api_url: String,
}

/// How the engine reaches farmers. Kept apart from [`Config`] because only the engine (and
/// farm-api, for sign-in codes by SMS) needs it.
#[derive(Debug, Clone)]
pub struct NotifyConfig {
    /// `PUSH_DELIVERY`: `fcm` or `log`. Default `fcm` when FCM credentials are set, else `log`.
    pub push: PushConfig,
    pub sms: SmsConfig,
    /// `NOTIFY_MAX_PER_HOUR`: notifications per farmer per hour, default 6. Severe alerts are
    /// always sent and not counted against it.
    pub max_per_hour: u32,
    /// `NOTIFY_SMS_AFTER_SECS`: also send an SMS when the app has not synced for this long.
    /// Default 21600 (6 h).
    pub sms_after: Duration,
}

impl SmsConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`SmsConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let sms = r.sms();
        r.finish()?;
        Ok(sms)
    }
}

impl NotifyConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`NotifyConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let credentials = r.secret("FCM_CREDENTIALS");
        let default = if credentials.is_some() { "fcm" } else { "log" };
        let push = match r.get("PUSH_DELIVERY").as_deref().unwrap_or(default) {
            "log" => PushConfig::Log,
            "fcm" => match credentials {
                Some(credentials) => PushConfig::Fcm(FcmConfig {
                    credentials,
                    api_url: r.url("FCM_API_URL", FCM_API_URL),
                }),
                None => {
                    r.fail("PUSH_DELIVERY=fcm needs FCM_CREDENTIALS_FILE".into());
                    PushConfig::Log
                }
            },
            other => {
                r.fail(format!(
                    "PUSH_DELIVERY={other:?} is invalid: expected fcm or log"
                ));
                PushConfig::Log
            }
        };
        if r.env == AppEnv::Production && matches!(push, PushConfig::Log) {
            r.fail(
                "PUSH_DELIVERY=log would not reach farmers in production: set FCM_CREDENTIALS_FILE"
                    .into(),
            );
        }
        let sms = r.sms();
        let max_per_hour: u32 = r.parse("NOTIFY_MAX_PER_HOUR", 6);
        if max_per_hour == 0 {
            r.fail("NOTIFY_MAX_PER_HOUR must be at least 1".into());
        }
        let sms_after: u64 = r.parse("NOTIFY_SMS_AFTER_SECS", 6 * 3600);
        r.finish()?;
        Ok(Self {
            push,
            sms,
            max_per_hour,
            sms_after: Duration::from_secs(sms_after),
        })
    }
}

/// How farm-migrate creates the keyspace. Kept apart from [`Config`] because only the
/// migration runner needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaConfig {
    /// `SCYLLA_REPLICATION`: `datacenter:factor` pairs, e.g. `dc1:3` or `dc1:3,dc2:3`
    /// (NetworkTopologyStrategy). Local default `datacenter1:1`, the docker-compose node.
    /// Required outside local. Only used when the keyspace does not exist yet.
    pub replication: Vec<(String, u32)>,
}

impl SchemaConfig {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(env_lookup)
    }

    /// Same as [`SchemaConfig::from_env`], reading variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut r = Reader::new(&lookup);
        let raw = r.address("SCYLLA_REPLICATION", "datacenter1:1");
        let mut replication = Vec::new();
        for pair in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let parsed = pair.split_once(':').and_then(|(dc, rf)| {
                let dc = dc.trim();
                let rf: u32 = rf.trim().parse().ok()?;
                let valid = !dc.is_empty()
                    && dc
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
                (valid && rf > 0).then(|| (dc.to_owned(), rf))
            });
            match parsed {
                Some(p) if replication.iter().any(|(dc, _)| *dc == p.0) => {
                    r.fail(format!(
                        "SCYLLA_REPLICATION names datacenter {:?} twice",
                        p.0
                    ));
                }
                Some(p) => replication.push(p),
                None => r.fail(format!(
                    "SCYLLA_REPLICATION: {pair:?} is not datacenter:factor (e.g. dc1:3)"
                )),
            }
        }
        if replication.is_empty() && !raw.is_empty() {
            r.fail("SCYLLA_REPLICATION has no datacenter:factor pairs".into());
        }
        r.finish()?;
        Ok(Self { replication })
    }
}

fn env_lookup(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn any_addr(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
}

fn is_cql_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s.len() <= 48
}

/// Reads variables and collects every problem, so one failed start shows all of them.
struct Reader<'a> {
    lookup: &'a dyn Fn(&str) -> Option<String>,
    env: AppEnv,
    /// Missing addresses and credentials are errors (outside local, for what the service uses).
    strict: bool,
    errors: Vec<String>,
}

impl<'a> Reader<'a> {
    fn new(lookup: &'a dyn Fn(&str) -> Option<String>) -> Self {
        let mut r = Self {
            lookup,
            env: AppEnv::Local,
            strict: false,
            errors: Vec::new(),
        };
        if let Some(raw) = r.get("APP_ENV") {
            match raw.parse() {
                Ok(env) => r.env = env,
                Err(e) => r.fail(format!("APP_ENV: {e}")),
            }
        }
        r.strict = !r.env.is_local();
        r
    }

    fn fail(&mut self, msg: String) {
        self.errors.push(msg);
    }

    fn finish(self) -> Result<()> {
        if self.errors.is_empty() {
            return Ok(());
        }
        bail!(
            "invalid configuration (APP_ENV={}):\n  - {}\nSee .env.example and docs/config-and-secrets.md.",
            self.env,
            self.errors.join("\n  - ")
        )
    }

    /// A set, non-blank variable, trimmed.
    fn get(&self, key: &str) -> Option<String> {
        (self.lookup)(key)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }

    /// An address or identity: the local default is used only when not [`Reader::strict`].
    fn address(&mut self, key: &str, local_default: &str) -> String {
        match self.get(key) {
            Some(v) => v,
            None if !self.strict => local_default.to_owned(),
            None => {
                self.fail(format!("{key} is required when APP_ENV={}", self.env));
                String::new()
            }
        }
    }

    /// A typed, non-secret value with a default valid in every environment.
    fn parse<T>(&mut self, key: &str, default: T) -> T
    where
        T: FromStr,
        T::Err: fmt::Display,
    {
        let Some(raw) = self.get(key) else {
            return default;
        };
        raw.parse().unwrap_or_else(|e| {
            self.fail(format!("{key}={raw:?} is invalid: {e}"));
            default
        })
    }

    /// An http(s) URL with a default.
    fn url(&mut self, key: &str, default: &str) -> String {
        let url = self.get(key).unwrap_or_else(|| default.to_owned());
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.fail(format!("{key}={url:?} is not an http(s) URL"));
        }
        url.trim_end_matches('/').to_owned()
    }

    /// `SMS_DELIVERY`: `twilio` or `log`. Default `twilio` when `TWILIO_ACCOUNT_SID` is set.
    fn sms(&mut self) -> SmsConfig {
        let sid = self.get("TWILIO_ACCOUNT_SID");
        let default = if sid.is_some() { "twilio" } else { "log" };
        let sms = match self.get("SMS_DELIVERY").as_deref().unwrap_or(default) {
            "log" => SmsConfig::Log,
            "twilio" => {
                let token = self.secret("TWILIO_AUTH_TOKEN");
                let from = self.get("TWILIO_FROM");
                let api_url = self.url("TWILIO_API_URL", TWILIO_API_URL);
                match (sid, token, from) {
                    (Some(account_sid), Some(auth_token), Some(from)) => {
                        SmsConfig::Twilio(TwilioConfig {
                            account_sid,
                            auth_token,
                            from,
                            api_url,
                        })
                    }
                    _ => {
                        self.fail(
                            "SMS_DELIVERY=twilio needs TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN_FILE \
                             and TWILIO_FROM"
                                .into(),
                        );
                        SmsConfig::Log
                    }
                }
            }
            other => {
                self.fail(format!(
                    "SMS_DELIVERY={other:?} is invalid: expected twilio or log"
                ));
                SmsConfig::Log
            }
        };
        if self.env == AppEnv::Production && matches!(sms, SmsConfig::Log) {
            self.fail(
                "SMS_DELIVERY=log would not reach farmers in production: set the TWILIO_* variables"
                    .into(),
            );
        }
        sms
    }

    /// A secret from `KEY` or `KEY_FILE`. Error messages never include the value.
    fn secret(&mut self, key: &str) -> Option<Secret> {
        let file_key = format!("{key}_FILE");
        match (self.get(key), self.get(&file_key)) {
            (Some(_), Some(_)) => {
                self.fail(format!("set {key} or {file_key}, not both"));
                None
            }
            (Some(v), None) => Some(Secret(v)),
            (None, Some(path)) => match std::fs::read_to_string(&path) {
                Ok(s) => {
                    let v = s.trim_end_matches(['\r', '\n']);
                    if v.is_empty() {
                        self.fail(format!("{file_key}: {path} is empty"));
                        None
                    } else {
                        Some(Secret(v.to_owned()))
                    }
                }
                Err(e) => {
                    self.fail(format!("{file_key}: cannot read {path}: {e}"));
                    None
                }
            },
            (None, None) => None,
        }
    }

    /// `{PREFIX}_USERNAME` + `{PREFIX}_PASSWORD[_FILE]`: both or neither; required when strict.
    fn credentials(&mut self, prefix: &str, what: &str) -> Option<Credentials> {
        let user_key = format!("{prefix}_USERNAME");
        let pass_key = format!("{prefix}_PASSWORD");
        match (self.get(&user_key), self.secret(&pass_key)) {
            (Some(username), Some(password)) => Some(Credentials { username, password }),
            (None, None) if !self.strict => None,
            (None, None) => {
                self.fail(format!(
                    "{what} credentials are required when APP_ENV={}: set {user_key} and {pass_key}_FILE",
                    self.env
                ));
                None
            }
            (Some(_), None) => {
                self.fail(format!(
                    "{user_key} is set but {pass_key} / {pass_key}_FILE is not"
                ));
                None
            }
            (None, Some(_)) => {
                self.fail(format!("{pass_key} is set but {user_key} is not"));
                None
            }
        }
    }

    fn nats_creds_file(&mut self) -> Option<PathBuf> {
        match self.get("NATS_CREDS_FILE").map(PathBuf::from) {
            Some(p) if p.is_file() => Some(p),
            Some(p) => {
                self.fail(format!(
                    "NATS_CREDS_FILE: {} is not a readable file",
                    p.display()
                ));
                None
            }
            None if !self.strict => None,
            None => {
                self.fail(format!(
                    "NATS_CREDS_FILE is required when APP_ENV={}",
                    self.env
                ));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn schema_config_defaults_to_the_local_node() {
        let cfg = SchemaConfig::from_lookup(lookup(&[])).expect("local default");
        assert_eq!(cfg.replication, vec![("datacenter1".to_owned(), 1)]);
    }

    #[test]
    fn schema_config_parses_several_datacenters() {
        let cfg = SchemaConfig::from_lookup(lookup(&[
            ("APP_ENV", "production"),
            ("SCYLLA_REPLICATION", "dc1:3, dc-2:3"),
        ]))
        .expect("valid");
        assert_eq!(
            cfg.replication,
            vec![("dc1".to_owned(), 3), ("dc-2".to_owned(), 3)]
        );
    }

    #[test]
    fn schema_config_requires_replication_outside_local_and_rejects_bad_pairs() {
        let err = SchemaConfig::from_lookup(lookup(&[("APP_ENV", "staging")]))
            .expect_err("required")
            .to_string();
        assert!(err.contains("SCYLLA_REPLICATION is required"), "{err}");

        let err = SchemaConfig::from_lookup(lookup(&[(
            "SCYLLA_REPLICATION",
            "dc1:0,dc'x:3,dc2,dc3:3,dc3:1",
        )]))
        .expect_err("invalid")
        .to_string();
        for bad in ["\"dc1:0\"", "\"dc'x:3\"", "\"dc2\"", "dc3\" twice"] {
            assert!(err.contains(bad), "{bad} missing from: {err}");
        }
    }

    const ALL: Uses = Uses {
        mqtt: true,
        nats: true,
    };

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| map.get(k).cloned()
    }

    /// A temp file holding `contents`, removed when dropped.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(contents: &str) -> Self {
            let path = std::env::temp_dir().join(format!("farm-config-{}", uuid::Uuid::new_v4()));
            std::fs::write(&path, contents).expect("write temp file");
            Self(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().expect("utf-8 temp path")
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn err(result: Result<Config>) -> String {
        format!("{:#}", result.expect_err("config should be rejected"))
    }

    #[test]
    fn local_runs_on_defaults_without_credentials() {
        let cfg = Config::from_lookup(ALL, lookup(&[])).expect("defaults are valid");
        assert_eq!(cfg.app_env, AppEnv::Local);
        assert_eq!(cfg.scylla_nodes, ["127.0.0.1:9042"]);
        assert_eq!(cfg.db_timeout, Duration::from_millis(200));
        assert_eq!(cfg.http_addr, any_addr(8080));
        assert!(cfg.scylla_auth.is_none() && cfg.mqtt_auth.is_none());
        assert!(cfg.nats_creds_file.is_none());
    }

    #[test]
    fn staging_lists_every_missing_value_at_once() {
        let msg = err(Config::from_lookup(ALL, lookup(&[("APP_ENV", "staging")])));
        for key in [
            "SCYLLA_NODES",
            "MQTT_HOST",
            "NATS_URL",
            "SCYLLA_USERNAME",
            "MQTT_USERNAME",
            "NATS_CREDS_FILE",
        ] {
            assert!(msg.contains(key), "{key} missing from: {msg}");
        }
    }

    #[test]
    fn production_loads_secrets_from_files() {
        let scylla_pw = TempFile::new("s3cret-scylla\n");
        let mqtt_pw = TempFile::new("s3cret-mqtt");
        let creds = TempFile::new("-----BEGIN NATS USER JWT-----");
        let cfg = Config::from_lookup(
            ALL,
            lookup(&[
                ("APP_ENV", "production"),
                ("SCYLLA_NODES", "10.0.0.1:9042, 10.0.0.2:9042"),
                ("SCYLLA_USERNAME", "farm_engine"),
                ("SCYLLA_PASSWORD_FILE", scylla_pw.path()),
                ("MQTT_HOST", "mqtt.internal"),
                ("MQTT_USERNAME", "farm-ingest"),
                ("MQTT_PASSWORD_FILE", mqtt_pw.path()),
                ("NATS_URL", "tls://nats.internal:4222"),
                ("NATS_CREDS_FILE", creds.path()),
            ]),
        )
        .expect("complete production config");

        assert_eq!(cfg.scylla_nodes, ["10.0.0.1:9042", "10.0.0.2:9042"]);
        let scylla = cfg.scylla_auth.as_ref().expect("scylla auth");
        assert_eq!(scylla.username, "farm_engine");
        assert_eq!(
            scylla.password.expose(),
            "s3cret-scylla",
            "trailing newline trimmed"
        );
        assert_eq!(
            cfg.mqtt_auth.as_ref().expect("mqtt auth").password.expose(),
            "s3cret-mqtt"
        );

        let printed = format!("{cfg:?}");
        assert!(
            !printed.contains("s3cret"),
            "secret leaked into Debug: {printed}"
        );
        assert!(printed.contains("[redacted]"));
    }

    #[test]
    fn unused_brokers_need_no_config_or_secrets() {
        let pw = TempFile::new("pw");
        let cfg = Config::from_lookup(
            Uses::default(),
            lookup(&[
                ("APP_ENV", "staging"),
                ("SCYLLA_NODES", "10.0.0.1:9042"),
                ("SCYLLA_USERNAME", "farm_api"),
                ("SCYLLA_PASSWORD_FILE", pw.path()),
            ]),
        )
        .expect("farm-api needs only ScyllaDB");
        assert!(cfg.mqtt_auth.is_none() && cfg.nats_creds_file.is_none());

        let msg = err(Config::from_lookup(
            Uses {
                nats: true,
                ..Uses::default()
            },
            lookup(&[("APP_ENV", "staging")]),
        ));
        assert!(msg.contains("NATS_URL") && !msg.contains("MQTT"), "{msg}");
    }

    #[test]
    fn secret_from_both_value_and_file_is_rejected() {
        let file = TempFile::new("a");
        let msg = err(Config::from_lookup(
            ALL,
            lookup(&[
                ("MQTT_USERNAME", "u"),
                ("MQTT_PASSWORD", "plain-value"),
                ("MQTT_PASSWORD_FILE", file.path()),
            ]),
        ));
        assert!(msg.contains("MQTT_PASSWORD or MQTT_PASSWORD_FILE"), "{msg}");
        assert!(
            !msg.contains("plain-value"),
            "secret leaked into error: {msg}"
        );
    }

    #[test]
    fn half_configured_credentials_are_rejected_even_locally() {
        let msg = err(Config::from_lookup(
            ALL,
            lookup(&[("SCYLLA_USERNAME", "farm")]),
        ));
        assert!(msg.contains("SCYLLA_PASSWORD"), "{msg}");

        let msg = err(Config::from_lookup(
            ALL,
            lookup(&[("SCYLLA_PASSWORD_FILE", "/nope/missing")]),
        ));
        assert!(msg.contains("cannot read /nope/missing"), "{msg}");
    }

    #[test]
    fn malformed_values_name_their_variable() {
        let msg = err(Config::from_lookup(
            ALL,
            lookup(&[
                ("APP_ENV", "prod"),
                ("MQTT_PORT", "99999"),
                ("SCYLLA_KEYSPACE", "farm-prod"),
                ("DB_MAX_IN_FLIGHT", "0"),
            ]),
        ));
        for expected in [
            "APP_ENV",
            "MQTT_PORT",
            "SCYLLA_KEYSPACE",
            "DB_MAX_IN_FLIGHT",
        ] {
            assert!(msg.contains(expected), "{expected} missing from: {msg}");
        }
    }

    #[test]
    fn auth_runs_locally_without_a_secret_and_logs_codes() {
        let cfg = AuthConfig::from_lookup(lookup(&[])).expect("local defaults");
        assert!(cfg.jwt_secret.is_none());
        assert_eq!(cfg.otp_delivery, OtpDelivery::Log);
    }

    #[test]
    fn auth_requires_a_long_secret_outside_local() {
        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&[("APP_ENV", "staging")])).expect_err("required")
        );
        assert!(msg.contains("JWT_SECRET is required"), "{msg}");

        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&[("JWT_SECRET", "short-s3cret")])).expect_err("short")
        );
        assert!(msg.contains("at least 32 bytes"), "{msg}");
        assert!(!msg.contains("short-s3cret"), "secret leaked: {msg}");
    }

    #[test]
    fn production_never_logs_sign_in_codes() {
        let secret = TempFile::new(&"k".repeat(48));
        let cfg = AuthConfig::from_lookup(lookup(&[
            ("APP_ENV", "production"),
            ("JWT_SECRET_FILE", secret.path()),
        ]))
        .expect("valid");
        assert_eq!(cfg.otp_delivery, OtpDelivery::Disabled);
        assert_eq!(cfg.jwt_secret.expect("secret").expose().len(), 48);

        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&[
                ("APP_ENV", "production"),
                ("JWT_SECRET_FILE", secret.path()),
                ("OTP_DELIVERY", "log"),
            ]))
            .expect_err("log refused")
        );
        assert!(msg.contains("OTP_DELIVERY=log"), "{msg}");

        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&[("OTP_DELIVERY", "email")])).expect_err("unknown")
        );
        assert!(msg.contains("OTP_DELIVERY"), "{msg}");
    }

    #[test]
    fn notifications_log_locally_and_need_real_channels_in_production() {
        let cfg = NotifyConfig::from_lookup(lookup(&[])).expect("local");
        assert!(matches!(cfg.push, PushConfig::Log));
        assert!(matches!(cfg.sms, SmsConfig::Log));
        assert_eq!((cfg.max_per_hour, cfg.sms_after.as_secs()), (6, 21_600));

        let msg = format!(
            "{:#}",
            NotifyConfig::from_lookup(lookup(&[("APP_ENV", "production")])).expect_err("refused")
        );
        assert!(msg.contains("PUSH_DELIVERY=log"), "{msg}");
        assert!(msg.contains("SMS_DELIVERY=log"), "{msg}");

        let token = TempFile::new("twilio-token\n");
        let fcm = TempFile::new(r#"{"project_id":"p"}"#);
        let vars = [
            ("APP_ENV", "production"),
            ("TWILIO_ACCOUNT_SID", "AC123"),
            ("TWILIO_AUTH_TOKEN_FILE", token.path()),
            ("TWILIO_FROM", "+15550001111"),
            ("FCM_CREDENTIALS_FILE", fcm.path()),
            ("NOTIFY_MAX_PER_HOUR", "3"),
        ];
        let cfg = NotifyConfig::from_lookup(lookup(&vars)).expect("production");
        let SmsConfig::Twilio(t) = &cfg.sms else {
            panic!("twilio")
        };
        assert_eq!(
            (
                t.account_sid.as_str(),
                t.auth_token.expose(),
                t.from.as_str()
            ),
            ("AC123", "twilio-token", "+15550001111")
        );
        assert_eq!(t.api_url, TWILIO_API_URL);
        assert!(matches!(&cfg.push, PushConfig::Fcm(f) if f.api_url == FCM_API_URL));
        assert_eq!(cfg.max_per_hour, 3);
        assert!(
            !format!("{cfg:?}").contains("twilio-token"),
            "token leaked into Debug"
        );

        let msg = format!(
            "{:#}",
            SmsConfig::from_lookup(lookup(&[("SMS_DELIVERY", "twilio")])).expect_err("incomplete")
        );
        assert!(msg.contains("TWILIO_FROM"), "{msg}");
    }

    #[test]
    fn a_fixed_test_code_is_local_only() {
        let both = [
            ("OTP_TEST_PHONE", "+85512345678"),
            ("OTP_TEST_CODE", "111222"),
        ];
        let cfg = AuthConfig::from_lookup(lookup(&both)).expect("local");
        let login = cfg.test_login.expect("test login");
        assert_eq!(
            (login.phone.as_str(), login.code.as_str()),
            ("+85512345678", "111222")
        );
        assert!(
            !format!("{login:?}").contains("111222"),
            "code leaked into Debug"
        );
        assert!(
            AuthConfig::from_lookup(lookup(&[]))
                .expect("none")
                .test_login
                .is_none()
        );

        let secret = TempFile::new(&"k".repeat(48));
        for env in ["staging", "production"] {
            let mut vars = both.to_vec();
            vars.extend([("APP_ENV", env), ("JWT_SECRET_FILE", secret.path())]);
            let msg = format!(
                "{:#}",
                AuthConfig::from_lookup(lookup(&vars)).expect_err("refused")
            );
            assert!(msg.contains("local development only"), "{env}: {msg}");
        }
        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&both[..1])).expect_err("half set")
        );
        assert!(msg.contains("both"), "{msg}");
        let msg = format!(
            "{:#}",
            AuthConfig::from_lookup(lookup(&[both[0], ("OTP_TEST_CODE", "1234")]))
                .expect_err("short")
        );
        assert!(msg.contains("6 digits"), "{msg}");
    }

    #[test]
    fn weather_uses_the_free_api_without_a_key_except_in_production() {
        let cfg = WeatherConfig::from_lookup(lookup(&[])).expect("local defaults");
        assert_eq!(cfg.api_url, OPEN_METEO_FREE_URL);
        assert!(cfg.api_key.is_none());
        assert_eq!(cfg.interval, Duration::from_secs(3600));

        let key = TempFile::new("om-s3cret\n");
        let cfg = WeatherConfig::from_lookup(lookup(&[
            ("APP_ENV", "production"),
            ("WEATHER_API_KEY_FILE", key.path()),
        ]))
        .expect("production with a key");
        assert_eq!(cfg.api_url, OPEN_METEO_PAID_URL);
        assert_eq!(cfg.api_key.expect("key").expose(), "om-s3cret");

        let msg = format!(
            "{:#}",
            WeatherConfig::from_lookup(lookup(&[
                ("APP_ENV", "production"),
                ("WEATHER_API_URL", "ftp://x"),
                ("WEATHER_INTERVAL_SECS", "5"),
            ]))
            .expect_err("invalid")
        );
        for expected in [
            "WEATHER_API_KEY is required",
            "WEATHER_API_URL",
            "WEATHER_INTERVAL_SECS",
        ] {
            assert!(msg.contains(expected), "{expected} missing from: {msg}");
        }
    }

    #[test]
    fn worker_defaults_only_locally() {
        let local = WorkerConfig::from_lookup(lookup(&[])).expect("local default");
        assert_eq!(local.worker_id, "engine-0");
        assert_eq!(local.workers, ["engine-0"]);

        let msg = format!(
            "{:#}",
            WorkerConfig::from_lookup(lookup(&[("APP_ENV", "production")]))
                .expect_err("WORKER_ID required")
        );
        assert!(msg.contains("WORKER_ID is required"), "{msg}");
    }

    #[test]
    fn worker_must_be_in_the_worker_set() {
        let msg = format!(
            "{:#}",
            WorkerConfig::from_lookup(lookup(&[
                ("WORKER_ID", "engine-2"),
                ("WORKERS", "engine-0,engine-1"),
            ]))
            .expect_err("not a member")
        );
        assert!(msg.contains("WORKERS must include"), "{msg}");
    }
}
