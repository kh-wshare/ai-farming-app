//! Shared building blocks for every farm service.
//!
//! * [`config`]    – typed configuration loaded from environment variables
//! * [`model`]     – domain types shared by ingest, engine and API
//! * [`db`]        – ScyllaDB session + prepared statements (single-partition queries only)
//! * [`messaging`] – authenticated NATS connection
//! * [`schema`]    – versioned migrations from `schema/` and the startup check
//! * [`telemetry`] – tracing and Prometheus metrics setup

pub mod config;
pub mod db;
pub mod messaging;
pub mod model;
pub mod schema;
pub mod telemetry;

pub use config::{
    AppEnv, AuthConfig, Config, OtpDelivery, SchemaConfig, Secret, Uses, WorkerConfig,
};
pub use db::Store;
