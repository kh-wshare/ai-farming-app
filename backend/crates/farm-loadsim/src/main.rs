//! farm-loadsim: publishes realistic readings for `SIM_FIELDS` fields × `SIM_DEVICES_PER_FIELD`
//! devices every `SIM_INTERVAL_SECS` seconds. Used for the load tests in NFR-04/05/06.
//!
//! Device ids are written to `SIM_DEVICES_FILE` (one `farm_id,field_id,device_id,kind` per line,
//! kind `soil` or `valve`) so `scripts/seed.sh` can register them in ScyllaDB.
//!
//! Traffic is shaped like a real fleet: each round of readings is spread evenly over the interval
//! (sensors are not synchronised), and each sensor's moisture drifts slowly instead of jumping, so
//! decisions change about as often as in a field.
//!
//! * `SIM_VALVES=1` adds one valve per field. Run the `valve-sim` binary to answer the engine's
//!   commands to them.
//! * `SIM_REUSE_DEVICES=1` reads the devices from that file instead of creating new ones, so a
//!   restart needs no new seed.
//! * `SIM_DURATION_SECS` stops after that many seconds and logs `published=… acked=…` (the
//!   broker's acknowledgements), which `scripts/loadtest.sh` checks. `0` only writes the devices
//!   file. Unset, it runs until stopped.

use std::{
    env,
    io::{IsTerminal, Write},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use rand::Rng;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use uuid::Uuid;

/// How long to wait for the broker to acknowledge the last readings before reporting.
const DRAIN: Duration = Duration::from_secs(10);

fn var<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// How often a batch of readings goes out: each round is spread over the interval in batches.
const BATCH_EVERY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Soil,
    Valve,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Soil => "soil",
            Kind::Valve => "valve",
        }
    }
}

/// `(farm_id, [(field_id, device_id, kind)])`. A field's valve comes after its sensors.
type Devices = (Uuid, Vec<(Uuid, Uuid, Kind)>);

fn new_devices(fields: usize, per_field: usize, valves: bool, out: &str) -> Result<Devices> {
    let farm_id = Uuid::new_v4();
    let devices: Vec<(Uuid, Uuid, Kind)> = (0..fields)
        .flat_map(|_| {
            let field = Uuid::new_v4();
            let sensors = (0..per_field).map(move |_| (field, Uuid::new_v4(), Kind::Soil));
            sensors.chain(valves.then(|| (field, Uuid::new_v4(), Kind::Valve)))
        })
        .collect();
    let mut f = std::fs::File::create(out).with_context(|| format!("cannot write {out}"))?;
    for (field, device, kind) in &devices {
        writeln!(f, "{farm_id},{field},{device},{}", kind.as_str())?;
    }
    Ok((farm_id, devices))
}

fn read_devices(path: &str) -> Result<Devices> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
    let mut farm = None;
    let mut devices = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let bad = || {
            format!(
                "{path}:{}: expected farm_id,field_id,device_id[,soil|valve]",
                n + 1
            )
        };
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        let kind = match cols.get(3) {
            None | Some(&"soil") => Kind::Soil,
            Some(&"valve") => Kind::Valve,
            Some(_) => bail!(bad()),
        };
        let ids: Vec<Uuid> = cols
            .iter()
            .take(3)
            .map(|s| Uuid::parse_str(s))
            .collect::<Result<_, _>>()
            .with_context(bad)?;
        let [farm_id, field, device] = ids[..] else {
            bail!(bad());
        };
        farm.get_or_insert(farm_id);
        devices.push((field, device, kind));
    }
    let Some(farm_id) = farm else {
        bail!("{path} has no devices");
    };
    Ok((farm_id, devices))
}

#[tokio::main]
async fn main() -> Result<()> {
    // Plain text when piped, so scripts/loadtest.sh can read the `published=… acked=…` line.
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let fields: usize = var("SIM_FIELDS", 50);
    let per_field: usize = var("SIM_DEVICES_PER_FIELD", 3);
    let interval = Duration::from_secs(var("SIM_INTERVAL_SECS", 60));
    let duration = env::var("SIM_DURATION_SECS")
        .ok()
        .map(|v| v.parse().map(Duration::from_secs))
        .transpose()
        .context("SIM_DURATION_SECS must be a whole number of seconds")?;
    let host: String = var("MQTT_HOST", "127.0.0.1".to_owned());
    let port: u16 = var("MQTT_PORT", 1883);
    let out: String = var("SIM_DEVICES_FILE", "sim-devices.csv".to_owned());
    // Optional broker account, for load tests against staging.
    let mqtt_user = env::var("MQTT_USERNAME").ok().filter(|v| !v.is_empty());
    let mqtt_pass = env::var("MQTT_PASSWORD").unwrap_or_default();

    let (farm_id, devices) = if var("SIM_REUSE_DEVICES", 0u8) == 1 {
        read_devices(&out)?
    } else {
        new_devices(fields, per_field, var("SIM_VALVES", 0u8) == 1, &out)?
    };
    // Only sensors publish readings.
    let sensors: Vec<Uuid> = devices
        .iter()
        .filter(|(_, _, kind)| *kind == Kind::Soil)
        .map(|(_, device, _)| *device)
        .collect();
    if sensors.is_empty() {
        bail!("no soil sensors in {out}");
    }
    if duration.is_some_and(|d| d.is_zero()) {
        tracing::info!(devices = devices.len(), file = %out, "devices written; not publishing");
        return Ok(());
    }

    let mut opts = MqttOptions::new(format!("loadsim-{}", Uuid::new_v4()), host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    if let Some(user) = mqtt_user {
        opts.set_credentials(user, mqtt_pass);
    }
    let (client, mut events) = AsyncClient::new(opts, 10_000);
    let acked = Arc::new(AtomicU64::new(0));
    let acks = acked.clone();
    tokio::spawn(async move {
        loop {
            match events.poll().await {
                Ok(Event::Incoming(Packet::PubAck(_))) => {
                    acks.fetch_add(1, Ordering::Relaxed);
                }
                Ok(_) => {}
                Err(e) => {
                    // rumqttc reconnects on the next poll.
                    tracing::warn!(error = %e, "MQTT connection error; retrying");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });

    let per_sec = sensors.len() as f64 / interval.as_secs_f64();
    tracing::info!(devices = sensors.len(), per_sec, file = %out, ?duration, "publishing");

    // Spread each round over the interval: `chunk` sensors every `every`.
    let slots =
        ((interval.as_millis() / BATCH_EVERY.as_millis()).max(1) as usize).min(sensors.len());
    let chunk = sensors.len().div_ceil(slots);
    let rounds = sensors.len().div_ceil(chunk);
    let every = interval / u32::try_from(rounds).context("too many devices")?;

    let published = AtomicU64::new(0);
    let publish = async {
        let mut rng = rand::rng();
        // Each sensor starts somewhere in the field's range and dries out slowly.
        let mut moisture: Vec<f32> = sensors
            .iter()
            .map(|_| rng.random_range(15.0..35.0_f32))
            .collect();
        let mut tick = tokio::time::interval(every);
        for (n, batch) in (0..sensors.len()).step_by(chunk).cycle().enumerate() {
            tick.tick().await;
            let round = (n / rounds) as u64;
            for (i, device) in sensors.iter().enumerate().skip(batch).take(chunk) {
                let m = &mut moisture[i];
                *m = (*m + rng.random_range(-0.4..0.3_f32)).clamp(10.0, 40.0);
                let payload = serde_json::json!({
                    "ts": Utc::now().timestamp(),
                    "m": {
                        "soil_moisture": *m,
                        "soil_temp": rng.random_range(24.0..32.0_f32),
                    },
                    "bat": rng.random_range(3.3..4.1_f32),
                    "seq": round + 1,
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
                published.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    };

    let Some(duration) = duration else {
        let result: Result<()> = publish.await;
        return result;
    };
    // Err means the deadline was reached, which is how a timed run ends.
    if let Ok(result) = tokio::time::timeout(duration, publish).await {
        result?;
    }
    let published = published.load(Ordering::Relaxed);
    let deadline = tokio::time::Instant::now() + DRAIN;
    while acked.load(Ordering::Relaxed) < published && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let acked = acked.load(Ordering::Relaxed);
    let _ = client.disconnect().await;
    tracing::info!(published, acked, "done");
    if acked < published {
        bail!("broker acknowledged {acked} of {published} readings");
    }
    Ok(())
}
