//! Notifications to farmers.
//!
//! The engine depends only on [`Notifier`]. v0 ships [`LogNotifier`] for local development;
//! FCM push and an SMS gateway (with the 6-hour offline fallback, FR-12) implement the same trait.

use std::{future::Future, pin::Pin};

use anyhow::Result;
use uuid::Uuid;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Notifier: Send + Sync {
    fn send<'a>(
        &'a self,
        farmer_id: Uuid,
        title: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<()>>;
}

/// Writes notifications to the log instead of sending them.
pub struct LogNotifier;

impl Notifier for LogNotifier {
    fn send<'a>(
        &'a self,
        farmer_id: Uuid,
        title: &'a str,
        body: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            tracing::info!(%farmer_id, title, body, "notification (log only)");
            Ok(())
        })
    }
}
