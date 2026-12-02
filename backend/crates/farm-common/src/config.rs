//! Typed configuration. Every service fails fast at startup if a value is malformed.

use std::{env, net::SocketAddr, time::Duration};

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct Config {
    /// Comma-separated ScyllaDB contact points, e.g. `127.0.0.1:9042`.
    pub scylla_nodes: Vec<String>,
    pub scylla_keyspace: String,
    /// Per-request timeout for database queries.
    pub db_timeout: Duration,
    /// Maximum in-flight DB queries per worker (back-pressure, tech spec §3.4).
    pub db_max_in_flight: usize,
    pub mqtt_host: String,
    pub mqtt_port: u16,
    pub nats_url: String,
    pub http_addr: SocketAddr,
    pub metrics_addr: SocketAddr,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            scylla_nodes: var_or("SCYLLA_NODES", "127.0.0.1:9042")
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
            scylla_keyspace: var_or("SCYLLA_KEYSPACE", "farm"),
            db_timeout: Duration::from_millis(parse("DB_TIMEOUT_MS", "200")?),
            db_max_in_flight: parse("DB_MAX_IN_FLIGHT", "256")?,
            mqtt_host: var_or("MQTT_HOST", "127.0.0.1"),
            mqtt_port: parse("MQTT_PORT", "1883")?,
            nats_url: var_or("NATS_URL", "nats://127.0.0.1:4222"),
            http_addr: parse("HTTP_ADDR", "0.0.0.0:8080")?,
            metrics_addr: parse("METRICS_ADDR", "0.0.0.0:9100")?,
        })
    }
}

fn var_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_owned())
}

fn parse<T>(key: &str, default: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    var_or(key, default)
        .parse()
        .with_context(|| format!("invalid value for {key}"))
}
