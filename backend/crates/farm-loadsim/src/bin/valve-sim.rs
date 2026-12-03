//! valve-sim: answers the engine's valve commands like a fleet of valves (tech spec §6.1).
//!
//! Subscribes to `farm/+/device/+/command` and, after `SIM_VALVE_DELAY_MS` (default 100 ms),
//! acknowledges each one on `.../ack` with `status: "done"` and 98% of the litres asked. A
//! command seen again (the engine's retry) is answered again with the same `cmd_id`, as a real
//! valve would after doing the work once. Runs until stopped; logs a count every 10 s.
//!
//! Used by `scripts/loadtest.sh` (`LOAD_VALVES=1`) and for trying automation locally.

use std::{
    env,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde_json::{Value, json};
use uuid::Uuid;

const COMMANDS: &str = "farm/+/device/+/command";

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let host = env::var("MQTT_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = env::var("MQTT_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(1883);
    let delay = Duration::from_millis(
        env::var("SIM_VALVE_DELAY_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100),
    );

    let mut opts = MqttOptions::new(format!("valve-sim-{}", Uuid::new_v4()), host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    if let Ok(user) = env::var("MQTT_USERNAME") {
        opts.set_credentials(user, env::var("MQTT_PASSWORD").unwrap_or_default());
    }
    let (client, mut events) = AsyncClient::new(opts, 10_000);
    let (commands, acked) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    {
        let (commands, acked) = (commands.clone(), acked.clone());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(10));
            loop {
                every.tick().await;
                tracing::info!(
                    commands = commands.load(Ordering::Relaxed),
                    acked = acked.load(Ordering::Relaxed),
                    "valve-sim"
                );
            }
        });
    }

    loop {
        let event = match events.poll().await {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "MQTT connection error; retrying");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let p = match event {
            Event::Incoming(Packet::ConnAck(_)) => {
                client.try_subscribe(COMMANDS, QoS::AtLeastOnce)?;
                tracing::info!(topic = COMMANDS, "valve-sim ready");
                continue;
            }
            Event::Incoming(Packet::Publish(p)) => p,
            _ => continue,
        };
        let Some(ack_topic) = p.topic.strip_suffix("/command").map(|t| format!("{t}/ack")) else {
            continue;
        };
        let Ok(cmd) = serde_json::from_slice::<Value>(&p.payload) else {
            tracing::warn!(topic = %p.topic, "unreadable command");
            continue;
        };
        commands.fetch_add(1, Ordering::Relaxed);
        let litres = cmd["litres"].as_f64().unwrap_or(0.0);
        let ack = json!({
            "cmd_id": cmd["cmd_id"],
            "status": "done",
            "litres_delivered": (litres * 0.98).round(),
        });
        let (client, acked) = (client.clone(), acked.clone());
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            match client
                .publish(ack_topic, QoS::AtLeastOnce, false, ack.to_string())
                .await
            {
                Ok(()) => {
                    acked.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => tracing::warn!(error = %e, "cannot publish ack"),
            }
        });
    }
}
