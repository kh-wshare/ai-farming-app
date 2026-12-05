//! Shared building blocks for every farm service.
//!
//! * [`config`]    – typed configuration loaded from environment variables
//! * [`model`]     – domain types shared by ingest, engine and API
//! * [`grid`]      – weather grid cells shared by the API and the weather puller
//! * [`weather`]   – severe weather in a forecast (UC-4)
//! * [`outbreak`]  – pest outbreaks shared between nearby fields (#30)
//! * [`db`]        – ScyllaDB session + prepared statements (single-partition queries only)
//! * [`messaging`] – authenticated NATS connection
//! * [`schema`]    – versioned migrations from `schema/` and the startup check
//! * [`telemetry`] – tracing and Prometheus metrics setup

pub mod config;
pub mod db;
pub mod grid;
pub mod messaging;
pub mod model;
pub mod outbreak;
pub mod schema;
pub mod telemetry;
pub mod weather;

pub use config::{
    AppEnv, AuthConfig, Config, FcmConfig, NotifyConfig, OtpDelivery, PushConfig, SchemaConfig,
    Secret, SmsConfig, TestLogin, TwilioConfig, Uses, WeatherConfig, WorkerConfig,
};
pub use db::Store;
