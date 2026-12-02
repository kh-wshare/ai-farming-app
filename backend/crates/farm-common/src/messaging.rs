//! NATS connection shared by farm-ingest and farm-engine.

use anyhow::{Context, Result};

use crate::Config;

/// Connects to NATS, authenticating with `NATS_CREDS_FILE` when it is set (always, outside local).
pub async fn connect_nats(cfg: &Config) -> Result<async_nats::Client> {
    let opts = match &cfg.nats_creds_file {
        Some(path) => async_nats::ConnectOptions::with_credentials_file(path)
            .await
            .with_context(|| format!("cannot load NATS credentials from {}", path.display()))?,
        None => async_nats::ConnectOptions::new(),
    };
    opts.connect(cfg.nats_url.as_str())
        .await
        .with_context(|| format!("cannot connect to NATS at {}", cfg.nats_url))
}
