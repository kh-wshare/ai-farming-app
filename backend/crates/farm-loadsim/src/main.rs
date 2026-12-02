//! farm-loadsim: publishes realistic readings for `SIM_FIELDS` fields × `SIM_DEVICES_PER_FIELD`
//! devices every `SIM_INTERVAL_SECS` seconds. Used for the load tests in NFR-04/05/06.
//!
//! Device ids are written to `SIM_DEVICES_FILE` (one `farm_id,field_id,device_id` per line) so
//! `scripts/seed.sh` can register them in ScyllaDB.

use std::{env, io::Write, time::Duration};

use anyhow::Result;
use chrono::Utc;
use rand::Rng;
use rumqttc::{AsyncClient, MqttOptions, QoS};
use uuid::Uuid;

fn var<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let fields: usize = var("SIM_FIELDS", 50);
    let per_field: usize = var("SIM_DEVICES_PER_FIELD", 3);
    let interval = Duration::from_secs(var("SIM_INTERVAL_SECS", 60));
    let host: String = var("MQTT_HOST", "127.0.0.1".to_owned());
    let port: u16 = var("MQTT_PORT", 1883);
    let out: String = var("SIM_DEVICES_FILE", "sim-devices.csv".to_owned());
    // Optional broker account, for load tests against staging.
    let mqtt_user = env::var("MQTT_USERNAME").ok().filter(|v| !v.is_empty());
    let mqtt_pass = env::var("MQTT_PASSWORD").unwrap_or_default();

    let farm_id = Uuid::new_v4();
    let devices: Vec<(Uuid, Uuid)> = (0..fields)
        .flat_map(|_| {
            let field = Uuid::new_v4();
            (0..per_field).map(move |_| (field, Uuid::new_v4()))
        })
        .collect();
    let mut f = std::fs::File::create(&out)?;
    for (field, device) in &devices {
        writeln!(f, "{farm_id},{field},{device}")?;
    }

    let mut opts = MqttOptions::new(format!("loadsim-{}", Uuid::new_v4()), host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    if let Some(user) = mqtt_user {
        opts.set_credentials(user, mqtt_pass);
    }
    let (client, mut events) = AsyncClient::new(opts, 10_000);
    tokio::spawn(async move { while events.poll().await.is_ok() {} });

    let per_sec = devices.len() as f64 / interval.as_secs_f64();
    tracing::info!(devices = devices.len(), per_sec, file = %out, "publishing");

    let mut tick = tokio::time::interval(interval);
    let mut seq: u64 = 0;
    loop {
        tick.tick().await;
        let mut rng = rand::rng();
        for (_, device) in &devices {
            seq += 1;
            let payload = serde_json::json!({
                "ts": Utc::now().timestamp(),
                "m": {
                    "soil_moisture": rng.random_range(12.0..38.0_f32),
                    "soil_temp": rng.random_range(24.0..32.0_f32),
                },
                "bat": rng.random_range(3.3..4.1_f32),
                "seq": seq,
            });
            let topic = format!("farm/{farm_id}/device/{device}/reading");
            client
                .publish(
                    topic,
                    QoS::AtLeastOnce,
                    false,
                    serde_json::to_vec(&payload)?,
                )
                .await?;
        }
    }
}
