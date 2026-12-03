//! farm-ingest: subscribes to device readings over MQTT, stores them, and wakes the field's loop.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use farm_common::{
    Config, Store, Uses, messaging,
    model::{ReadingPayload, WakeEvent, WakeReason, wake_shard},
    telemetry,
};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use tokio::sync::Semaphore;
use uuid::Uuid;

/// Readings more than this far from server time are rejected (tech spec §9, clock skew).
const MAX_SKEW_SECS: i64 = 600;
/// Shared subscription: several ingest instances split the stream between them.
const READINGS: &str = "$share/ingest/farm/+/device/+/reading";
/// Readings handled at once. Each one waits on ScyllaDB and NATS, so handling them one by one
/// caps an instance at a few hundred readings a second; when all slots are busy the MQTT loop
/// stops reading and the broker holds the rest.
const IN_FLIGHT: usize = 512;

/// device_id -> field_id; devices rarely move, so a process-local cache is enough for v0.
type DeviceFields = Arc<Mutex<HashMap<Uuid, Uuid>>>;

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = Config::from_env(Uses {
        mqtt: true,
        nats: true,
    })?;
    telemetry::init("farm-ingest", cfg.metrics_addr)?;

    let store = Store::connect(&cfg).await?;
    let nats = messaging::connect_nats(&cfg).await?;

    let mut opts = MqttOptions::new(
        format!("farm-ingest-{}", Uuid::new_v4()),
        &cfg.mqtt_host,
        cfg.mqtt_port,
    );
    opts.set_keep_alive(Duration::from_secs(30));
    if let Some(auth) = &cfg.mqtt_auth {
        opts.set_credentials(&auth.username, auth.password.expose());
    }
    let (client, mut events) = AsyncClient::new(opts, 1024);
    tracing::info!(host = %cfg.mqtt_host, port = cfg.mqtt_port, "ingest ready");

    let device_fields = DeviceFields::default();
    let slots = Arc::new(Semaphore::new(IN_FLIGHT));

    loop {
        let event = match events.poll().await {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "MQTT connection error; retrying");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let p = match event {
            // A clean session forgets subscriptions, so subscribe on every (re)connect, not once.
            Event::Incoming(Packet::ConnAck(_)) => {
                client.try_subscribe(READINGS, QoS::AtLeastOnce)?;
                tracing::info!(topic = READINGS, "subscribed");
                continue;
            }
            Event::Incoming(Packet::Publish(p)) => p,
            _ => continue,
        };

        let slot = slots.clone().acquire_owned().await?;
        let (store, nats, device_fields) = (store.clone(), nats.clone(), device_fields.clone());
        tokio::spawn(async move {
            match handle(&store, &nats, &device_fields, &p.topic, &p.payload).await {
                Ok(()) => metrics::counter!("readings_accepted_total").increment(1),
                Err(e) => {
                    metrics::counter!("readings_rejected_total").increment(1);
                    tracing::debug!(topic = %p.topic, error = %e, "reading rejected");
                }
            }
            drop(slot);
        });
    }
}

async fn handle(
    store: &Store,
    nats: &async_nats::Client,
    device_fields: &DeviceFields,
    topic: &str,
    payload: &[u8],
) -> Result<()> {
    let device_id = device_from_topic(topic)?;
    let reading: ReadingPayload =
        serde_json::from_slice(payload).context("invalid JSON payload")?;
    let ts = validate_ts(reading.ts, Utc::now())?;

    store
        .insert_reading(device_id, ts, &reading.m, reading.bat)
        .await?;

    let cached = cache(device_fields).get(&device_id).copied();
    let field_id = match cached {
        Some(f) => f,
        None => {
            let Some(f) = store.device_field(device_id).await? else {
                bail!("unknown device {device_id}")
            };
            cache(device_fields).insert(device_id, f);
            f
        }
    };
    let wake = WakeEvent {
        field_id,
        reason: WakeReason::Data,
        ts: Utc::now(),
    };
    nats.publish(
        format!("wake.{}", wake_shard(field_id)),
        serde_json::to_vec(&wake)?.into(),
    )
    .await?;
    Ok(())
}

/// The cache, even if a handler panicked while holding it (the map is never left half-written).
fn cache(m: &DeviceFields) -> std::sync::MutexGuard<'_, HashMap<Uuid, Uuid>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `farm/{farm_id}/device/{device_id}/reading` → device_id
fn device_from_topic(topic: &str) -> Result<Uuid> {
    let parts: Vec<&str> = topic.split('/').collect();
    match parts.as_slice() {
        ["farm", _, "device", device, "reading"] => Ok(Uuid::parse_str(device)?),
        _ => bail!("unexpected topic {topic}"),
    }
}

fn validate_ts(ts: i64, now: DateTime<Utc>) -> Result<DateTime<Utc>> {
    let t = DateTime::from_timestamp(ts, 0).context("timestamp out of range")?;
    if (t - now).num_seconds().abs() > MAX_SKEW_SECS {
        bail!("timestamp {t} too far from server time");
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_device_id_from_topic() {
        let id = Uuid::new_v4();
        let topic = format!("farm/{}/device/{id}/reading", Uuid::new_v4());
        assert_eq!(device_from_topic(&topic).expect("valid topic"), id);
        assert!(device_from_topic("farm/x/device/not-a-uuid/reading").is_err());
        assert!(device_from_topic("other/topic").is_err());
    }

    #[test]
    fn rejects_skewed_timestamps() {
        let now = Utc::now();
        assert!(validate_ts(now.timestamp(), now).is_ok());
        assert!(validate_ts(now.timestamp() - 3600, now).is_err());
    }
}
