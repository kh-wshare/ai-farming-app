//! farm-ingest: subscribes to device readings over MQTT, stores them, and wakes the field's loop.

use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use farm_common::{
    Config, Store, Uses, messaging,
    model::{ReadingPayload, WakeEvent, WakeReason, wake_shard},
    telemetry,
};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use uuid::Uuid;

/// Readings more than this far from server time are rejected (tech spec §9, clock skew).
const MAX_SKEW_SECS: i64 = 600;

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
    // Shared subscription: several ingest instances split the stream between them.
    client
        .subscribe("$share/ingest/farm/+/device/+/reading", QoS::AtLeastOnce)
        .await?;
    tracing::info!(host = %cfg.mqtt_host, port = cfg.mqtt_port, "ingest ready");

    // device_id -> field_id; devices rarely move, so a process-local cache is enough for v0.
    let mut device_fields: HashMap<Uuid, Uuid> = HashMap::new();

    loop {
        let event = match events.poll().await {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "MQTT connection error; retrying");
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        let Event::Incoming(Packet::Publish(p)) = event else {
            continue;
        };

        match handle(&store, &nats, &mut device_fields, &p.topic, &p.payload).await {
            Ok(()) => metrics::counter!("readings_accepted_total").increment(1),
            Err(e) => {
                metrics::counter!("readings_rejected_total").increment(1);
                tracing::debug!(topic = %p.topic, error = %e, "reading rejected");
            }
        }
    }
}

async fn handle(
    store: &Store,
    nats: &async_nats::Client,
    device_fields: &mut HashMap<Uuid, Uuid>,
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

    let field_id = match device_fields.get(&device_id) {
        Some(f) => *f,
        None => {
            let Some(f) = store.device_field(device_id).await? else {
                bail!("unknown device {device_id}")
            };
            device_fields.insert(device_id, f);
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
