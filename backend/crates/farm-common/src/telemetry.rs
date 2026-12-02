//! Logging and metrics. Call [`init`] once at the top of every binary.

use std::net::SocketAddr;

use anyhow::{Context, Result};
use metrics_exporter_prometheus::PrometheusBuilder;
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

/// Sets up JSON logs (`RUST_LOG` controls the level) and a Prometheus `/metrics` listener.
pub fn init(service: &str, metrics_addr: SocketAddr) -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().json().with_current_span(false))
        .try_init()
        .context("tracing already initialised")?;

    PrometheusBuilder::new()
        .with_http_listener(metrics_addr)
        .add_global_label("service", service)
        .install()
        .context("failed to start Prometheus exporter")?;

    tracing::info!(%metrics_addr, service, "telemetry ready");
    Ok(())
}
