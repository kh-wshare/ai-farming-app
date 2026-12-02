//! farm-migrate: applies `schema/` to ScyllaDB.
//!
//!     farm-migrate          create the keyspace if needed, apply pending migrations
//!     farm-migrate status   list each migration and whether it is applied
//!
//! Reads the same `SCYLLA_*` variables as the services, plus `SCYLLA_REPLICATION` for a new
//! keyspace. Outside local, run it with a ScyllaDB role that may change the schema; the
//! services' own role needs only data permissions. See schema/README.md.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use farm_common::{
    Config, SchemaConfig, Uses,
    schema::{self, MIGRATIONS, State},
};
use scylla::client::session_builder::SessionBuilder;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,scylla=warn".into()),
        )
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr)
        .init();

    let command = std::env::args().nth(1).unwrap_or_else(|| "up".into());
    if !matches!(command.as_str(), "up" | "status") {
        bail!("unknown command {command:?}; use `farm-migrate` (apply) or `farm-migrate status`");
    }

    let cfg = Config::from_env(Uses::default())?;
    let mut builder = SessionBuilder::new().known_nodes(&cfg.scylla_nodes);
    if let Some(auth) = &cfg.scylla_auth {
        builder = builder.user(&auth.username, auth.password.expose());
    }
    let session = builder.build().await.map_err(|e| {
        anyhow::anyhow!("cannot connect to ScyllaDB at {:?}: {e}", cfg.scylla_nodes)
    })?;
    let keyspace = cfg.scylla_keyspace.as_str();

    if command == "status" {
        for s in schema::status(&session, keyspace, MIGRATIONS).await? {
            let state = match s.state {
                State::Applied { at } => format!("applied {}", at.format("%Y-%m-%d %H:%M UTC")),
                State::Changed { at } => format!(
                    "CHANGED since it was applied {}",
                    at.format("%Y-%m-%d %H:%M UTC")
                ),
                State::Partial { done } => {
                    format!(
                        "FAILED after {done}/{} statements; next run resumes",
                        s.statements
                    )
                }
                State::Pending => "pending".into(),
            };
            println!("{:<32} {state}", s.migration.to_string());
        }
        return Ok(());
    }

    let schema_cfg = SchemaConfig::from_env()?;
    schema::create_keyspace(&session, keyspace, &schema_cfg).await?;
    let applied = schema::migrate(&session, keyspace, MIGRATIONS).await?;
    match applied.as_slice() {
        [] => println!(
            "✓ {keyspace} is up to date ({} migrations)",
            MIGRATIONS.len()
        ),
        list => println!(
            "✓ applied {} to {keyspace}",
            list.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
    Ok(())
}
