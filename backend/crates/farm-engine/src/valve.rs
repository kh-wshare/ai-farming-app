//! Valve command path (FR-11, tech spec §6.1).
//!
//! A command goes out only when the safety guard returned `Automate` (the farmer opted in, the
//! confidence is at or above their threshold and every hard rule passed) and the field has a
//! valve. The engine publishes it on `farm/{farm_id}/device/{device_id}/command` and waits for the
//! valve's answer on `.../ack`:
//!
//! * no answer: the same command (same `cmd_id`, so the valve acts on it at most once) is sent
//!   again every [`Timing::retry_every`];
//! * still none after [`Timing::ack_timeout`]: the command is marked `no_ack` and the farmer is
//!   alerted. The engine keeps listening until the command expires: a late `done` is still
//!   recorded and counted towards the daily water cap, because the valve did water;
//! * `done`: the delivered litres are added to `field_counters.water_litres`;
//! * anything else (`failed`, `expired`): recorded, and the farmer is alerted.
//!
//! Every engine worker subscribes to all acks and handles only the commands it sent; there is one
//! ack per command, so the extra traffic is small. Pending commands live in memory: if a worker
//! restarts while one is in flight, its row stays `sent`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::Result;
use chrono::{DateTime, Utc};
use farm_common::{Config, Store, db::CommandEnd};
use farm_notify::{Kind, Notification, Notifier, Severity};
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{oneshot, watch},
    time::Instant,
};
use uuid::Uuid;

/// Every valve's acknowledgements.
pub const ACK_TOPIC: &str = "farm/+/device/+/ack";

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long to wait for an ack before sending the command again.
    pub retry_every: Duration,
    /// When to give up and alert the farmer (FR-11: 60 s).
    pub ack_timeout: Duration,
    /// How long a command stays valid; the valve ignores it afterwards.
    pub expires_in: chrono::Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            retry_every: Duration::from_secs(15),
            ack_timeout: Duration::from_secs(60),
            expires_in: chrono::Duration::hours(1),
        }
    }
}

/// `farm/{farm_id}/device/{device_id}/command` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandPayload {
    pub cmd_id: Uuid,
    pub action: String,
    pub litres: f32,
    /// Unix seconds.
    pub expires_at: i64,
}

/// `farm/{farm_id}/device/{device_id}/ack` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AckPayload {
    pub cmd_id: Uuid,
    pub status: String,
    #[serde(default)]
    pub litres_delivered: Option<f32>,
}

/// What the engine asks a valve to do.
#[derive(Debug, Clone)]
pub struct Command {
    /// The decision that caused it: one decision, at most one watering.
    pub cmd_id: Uuid,
    pub field_id: Uuid,
    pub farm_id: Uuid,
    pub device_id: Uuid,
    pub farmer_id: Option<Uuid>,
    pub litres: f32,
}

pub fn command_topic(farm_id: Uuid, device_id: Uuid) -> String {
    format!("farm/{farm_id}/device/{device_id}/command")
}

fn device_from_ack_topic(topic: &str) -> Option<Uuid> {
    match topic.split('/').collect::<Vec<_>>().as_slice() {
        ["farm", _, "device", device, "ack"] => Uuid::parse_str(device).ok(),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    Done { litres: f32 },
    Refused { status: &'static str },
}

fn outcome(ack: &AckPayload, asked: f32) -> Outcome {
    match ack.status.as_str() {
        "done" => Outcome::Done {
            litres: ack.litres_delivered.unwrap_or(asked),
        },
        "expired" => Outcome::Refused { status: "expired" },
        _ => Outcome::Refused { status: "failed" },
    }
}

struct Pending {
    device_id: Uuid,
    tx: oneshot::Sender<AckPayload>,
}

pub struct Valves {
    client: AsyncClient,
    pending: Mutex<HashMap<Uuid, Pending>>,
    subscribed: watch::Sender<bool>,
    store: Store,
    notifier: Arc<dyn Notifier>,
    timing: Timing,
}

impl Valves {
    /// Connects to the broker and starts listening for acks.
    pub fn connect(
        cfg: &Config,
        client_id: String,
        store: Store,
        notifier: Arc<dyn Notifier>,
        timing: Timing,
    ) -> Arc<Self> {
        let mut opts = MqttOptions::new(client_id, &cfg.mqtt_host, cfg.mqtt_port);
        opts.set_keep_alive(Duration::from_secs(30));
        if let Some(auth) = &cfg.mqtt_auth {
            opts.set_credentials(&auth.username, auth.password.expose());
        }
        let (client, mut events) = AsyncClient::new(opts, 256);
        let valves = Arc::new(Self {
            client,
            pending: Mutex::default(),
            subscribed: watch::Sender::new(false),
            store,
            notifier,
            timing,
        });

        let weak = Arc::downgrade(&valves);
        tokio::spawn(async move {
            loop {
                let event = events.poll().await;
                let Some(v) = weak.upgrade() else { break };
                match event {
                    // A clean session forgets subscriptions: subscribe on every (re)connect.
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        v.subscribed.send_replace(false);
                        if let Err(e) = v.client.try_subscribe(ACK_TOPIC, QoS::AtLeastOnce) {
                            tracing::warn!(error = %e, "cannot subscribe to valve acks");
                        }
                    }
                    Ok(Event::Incoming(Packet::SubAck(_))) => {
                        v.subscribed.send_replace(true);
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => v.on_ack(&p.topic, &p.payload),
                    Ok(_) => {}
                    Err(e) => {
                        v.subscribed.send_replace(false);
                        tracing::warn!(error = %e, "valve MQTT connection error; retrying");
                        drop(v);
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        });
        valves
    }

    /// Waits until the ack subscription is in place, so no early ack is missed.
    pub async fn ready(&self) {
        let mut rx = self.subscribed.subscribe();
        let _ = rx.wait_for(|s| *s).await;
    }

    /// Records the command and sends it. Retries, the ack and the farmer alert are handled in
    /// the background; this returns once the command is stored.
    pub async fn send(self: &Arc<Self>, cmd: Command) -> Result<()> {
        let sent_at = Utc::now();
        let expires_at = sent_at + self.timing.expires_in;
        self.store
            .insert_command(
                cmd.field_id,
                cmd.cmd_id,
                cmd.device_id,
                cmd.litres,
                sent_at,
                expires_at,
            )
            .await?;
        let payload = serde_json::to_vec(&CommandPayload {
            cmd_id: cmd.cmd_id,
            action: "open".into(),
            litres: cmd.litres,
            expires_at: expires_at.timestamp(),
        })?;
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(
            cmd.cmd_id,
            Pending {
                device_id: cmd.device_id,
                tx,
            },
        );
        tokio::spawn(self.clone().track(cmd, sent_at, expires_at, payload, rx));
        Ok(())
    }

    fn on_ack(&self, topic: &str, payload: &[u8]) {
        let (Some(device_id), Ok(ack)) = (
            device_from_ack_topic(topic),
            serde_json::from_slice::<AckPayload>(payload),
        ) else {
            metrics::counter!("valve_acks_invalid_total").increment(1);
            tracing::debug!(topic, "invalid valve ack");
            return;
        };
        let mut pending = lock(&self.pending);
        match pending.get(&ack.cmd_id) {
            Some(p) if p.device_id == device_id => {
                if let Some(p) = pending.remove(&ack.cmd_id) {
                    let _ = p.tx.send(ack);
                }
            }
            Some(_) => {
                metrics::counter!("valve_acks_invalid_total").increment(1);
                tracing::warn!(cmd_id = %ack.cmd_id, %device_id, "ack from a device the command was not sent to");
            }
            // Another worker's command, or a duplicate of one already answered.
            None => metrics::counter!("valve_acks_unmatched_total").increment(1),
        }
    }

    async fn track(
        self: Arc<Self>,
        cmd: Command,
        sent_at: DateTime<Utc>,
        expires_at: DateTime<Utc>,
        payload: Vec<u8>,
        mut rx: oneshot::Receiver<AckPayload>,
    ) {
        let topic = command_topic(cmd.farm_id, cmd.device_id);
        let started = Instant::now();
        let deadline = started + self.timing.ack_timeout;
        let mut attempts = 0;
        let mut ack = loop {
            attempts += 1;
            if let Err(e) = self
                .client
                .publish(topic.as_str(), QoS::AtLeastOnce, false, payload.clone())
                .await
            {
                tracing::warn!(cmd_id = %cmd.cmd_id, error = %e, "cannot publish valve command");
            }
            if attempts == 1 {
                metrics::counter!("valve_commands_sent_total").increment(1);
            } else {
                metrics::counter!("valve_command_retries_total").increment(1);
            }
            let wait = self
                .timing
                .retry_every
                .min(deadline.saturating_duration_since(Instant::now()));
            match tokio::time::timeout(wait, &mut rx).await {
                Ok(Ok(ack)) => break Some(ack),
                Ok(Err(_)) => break None,
                Err(_) if Instant::now() >= deadline => break None,
                Err(_) => {}
            }
        };

        let mut late = false;
        if ack.is_none() {
            metrics::counter!("valve_no_ack_total").increment(1);
            if let Err(e) = self.on_silence(&cmd, sent_at, attempts).await {
                tracing::warn!(cmd_id = %cmd.cmd_id, error = %format!("{e:#}"), "cannot record missing valve ack");
            }
            // Keep listening until the valve would ignore the command anyway.
            let left = (expires_at - Utc::now()).to_std().unwrap_or_default();
            ack = match tokio::time::timeout(left, &mut rx).await {
                Ok(Ok(ack)) => Some(ack),
                _ => None,
            };
            late = true;
        }
        lock(&self.pending).remove(&cmd.cmd_id);

        if let Some(ack) = ack {
            metrics::histogram!("valve_ack_seconds").record(started.elapsed().as_secs_f64());
            if let Err(e) = self.on_answer(&cmd, sent_at, attempts, &ack, late).await {
                tracing::warn!(cmd_id = %cmd.cmd_id, error = %format!("{e:#}"), "cannot record valve ack");
            }
        }
    }

    async fn on_answer(
        &self,
        cmd: &Command,
        sent_at: DateTime<Utc>,
        attempts: i32,
        ack: &AckPayload,
        late: bool,
    ) -> Result<()> {
        let now = Utc::now();
        let store = &self.store;
        match outcome(ack, cmd.litres) {
            Outcome::Done { litres } => {
                metrics::counter!("valve_acks_total", "status" => "done").increment(1);
                let end = CommandEnd {
                    status: "done",
                    attempts,
                    acked_at: Some(now),
                    litres_delivered: Some(litres),
                };
                tokio::try_join!(
                    store.finish_command(cmd.field_id, cmd.cmd_id, sent_at, &end),
                    store.count_watering(cmd.field_id, litres, now),
                )?;
                tracing::info!(field_id = %cmd.field_id, cmd_id = %cmd.cmd_id, litres, attempts, "valve watered");
                if late {
                    self.alert(
                        cmd,
                        "Watering confirmed",
                        &format!("The valve answered late, but it delivered {litres:.0} L."),
                        now,
                    )
                    .await?;
                }
            }
            Outcome::Refused { status } => {
                metrics::counter!("valve_acks_total", "status" => status).increment(1);
                store
                    .finish_command(
                        cmd.field_id,
                        cmd.cmd_id,
                        sent_at,
                        &CommandEnd {
                            status,
                            attempts,
                            acked_at: Some(now),
                            litres_delivered: ack.litres_delivered,
                        },
                    )
                    .await?;
                if let Some(litres) = ack.litres_delivered.filter(|l| *l > 0.0) {
                    store.count_watering(cmd.field_id, litres, now).await?;
                }
                tracing::warn!(field_id = %cmd.field_id, cmd_id = %cmd.cmd_id, status, "valve did not water");
                self.alert(
                    cmd,
                    "Valve did not water",
                    &format!(
                        "The valve reported \"{status}\" for {:.0} L. Please check it.",
                        cmd.litres
                    ),
                    now,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn on_silence(&self, cmd: &Command, sent_at: DateTime<Utc>, attempts: i32) -> Result<()> {
        let now = Utc::now();
        self.store
            .finish_command(
                cmd.field_id,
                cmd.cmd_id,
                sent_at,
                &CommandEnd {
                    status: "no_ack",
                    attempts,
                    acked_at: None,
                    litres_delivered: None,
                },
            )
            .await?;
        tracing::warn!(field_id = %cmd.field_id, cmd_id = %cmd.cmd_id, attempts, "valve did not answer");
        self.alert(
            cmd,
            "Valve not responding",
            &format!(
                "We asked the valve for {:.0} L but it did not answer. Please check it.",
                cmd.litres
            ),
            now,
        )
        .await
    }

    async fn alert(
        &self,
        cmd: &Command,
        title: &str,
        body: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let Some(farmer_id) = cmd.farmer_id else {
            return Ok(());
        };
        // The farmer may have to go and open or close the valve by hand.
        self.notifier
            .send(Notification {
                farmer_id,
                kind: Kind::Valve,
                field_id: Some(cmd.field_id),
                title: title.to_owned(),
                body: body.to_owned(),
                severity: Severity::Severe,
            })
            .await?;
        self.store.count_alert(cmd.field_id, now).await
    }
}

/// The map is never left half-written, so a panic elsewhere does not poison it for good.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_payload_matches_the_device_contract() {
        let cmd_id = Uuid::parse_str("6f9619ff-8b86-d011-b42d-00cf4fc964ff").expect("uuid");
        let json = serde_json::to_value(CommandPayload {
            cmd_id,
            action: "open".into(),
            litres: 1200.0,
            expires_at: 1_764_637_200,
        })
        .expect("json");
        assert_eq!(
            json,
            serde_json::json!({
                "cmd_id": "6f9619ff-8b86-d011-b42d-00cf4fc964ff",
                "action": "open",
                "litres": 1200.0,
                "expires_at": 1_764_637_200,
            })
        );
    }

    #[test]
    fn parses_acks_and_their_topic() {
        let ack: AckPayload = serde_json::from_str(
            r#"{"cmd_id":"6f9619ff-8b86-d011-b42d-00cf4fc964ff","status":"done","litres_delivered":1185}"#,
        )
        .expect("ack");
        assert_eq!(ack.litres_delivered, Some(1185.0));
        let device = Uuid::new_v4();
        let topic = format!("farm/{}/device/{device}/ack", Uuid::new_v4());
        assert_eq!(device_from_ack_topic(&topic), Some(device));
        assert_eq!(
            device_from_ack_topic(&topic.replace("/ack", "/reading")),
            None
        );
        assert_eq!(device_from_ack_topic("farm/x/device/nope/ack"), None);
    }

    #[test]
    fn only_done_counts_as_watered() {
        let ack = |status: &str, delivered| AckPayload {
            cmd_id: Uuid::nil(),
            status: status.into(),
            litres_delivered: delivered,
        };
        assert_eq!(
            outcome(&ack("done", Some(1185.0)), 1200.0),
            Outcome::Done { litres: 1185.0 }
        );
        assert_eq!(
            outcome(&ack("done", None), 1200.0),
            Outcome::Done { litres: 1200.0 },
            "no measurement: assume what was asked"
        );
        assert_eq!(
            outcome(&ack("expired", None), 1200.0),
            Outcome::Refused { status: "expired" }
        );
        assert_eq!(
            outcome(&ack("jammed", Some(0.0)), 1200.0),
            Outcome::Refused { status: "failed" }
        );
    }

    /// Records notifications instead of sending them.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl Notifier for Recorder {
        fn send(&self, n: Notification) -> farm_notify::BoxFuture<'_, Result<()>> {
            assert_eq!(n.severity, Severity::Severe, "valve alerts are severe");
            assert_eq!(n.kind, Kind::Valve);
            assert!(n.field_id.is_some(), "names the field");
            lock(&self.0).push(n.title);
            Box::pin(async { Ok(()) })
        }
    }

    /// A valve that answers the n-th command it receives with `script[n]` (`None`: stays silent),
    /// optionally from the wrong device id.
    async fn fake_valve(
        cfg: &Config,
        farm_id: Uuid,
        device_id: Uuid,
        script: Vec<Option<(&'static str, Option<f32>, Uuid)>>,
    ) -> Arc<Mutex<Vec<CommandPayload>>> {
        let opts = MqttOptions::new(
            format!("fake-valve-{device_id}"),
            &cfg.mqtt_host,
            cfg.mqtt_port,
        );
        let (client, mut events) = AsyncClient::new(opts, 16);
        let received = Arc::new(Mutex::new(Vec::new()));
        let seen = received.clone();
        let (subscribed_tx, subscribed_rx) = oneshot::channel();
        let mut subscribed_tx = Some(subscribed_tx);
        tokio::spawn(async move {
            let mut n = 0;
            while let Ok(event) = events.poll().await {
                match event {
                    Event::Incoming(Packet::ConnAck(_)) => {
                        let _ = client
                            .try_subscribe(command_topic(farm_id, device_id), QoS::AtLeastOnce);
                    }
                    Event::Incoming(Packet::SubAck(_)) => {
                        if let Some(tx) = subscribed_tx.take() {
                            let _ = tx.send(());
                        }
                    }
                    Event::Incoming(Packet::Publish(p)) => {
                        let Ok(cmd) = serde_json::from_slice::<CommandPayload>(&p.payload) else {
                            continue;
                        };
                        lock(&seen).push(cmd.clone());
                        if let Some(Some((status, delivered, from))) = script.get(n).cloned() {
                            let ack = AckPayload {
                                cmd_id: cmd.cmd_id,
                                status: status.into(),
                                litres_delivered: delivered,
                            };
                            let topic = format!("farm/{farm_id}/device/{from}/ack");
                            let body = serde_json::to_vec(&ack).expect("json");
                            let _ = client.try_publish(topic, QoS::AtLeastOnce, false, body);
                        }
                        n += 1;
                    }
                    _ => {}
                }
            }
        });
        subscribed_rx.await.expect("fake valve subscribed");
        received
    }

    async fn wait_for_status(
        store: &Store,
        field_id: Uuid,
        status: &str,
    ) -> farm_common::db::CommandRow {
        let month = farm_common::db::month_key(Utc::now());
        for _ in 0..100 {
            let rows = store.commands(field_id, &month, 1).await.expect("commands");
            if let Some(row) = rows.into_iter().next().filter(|r| r.status == status) {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("command for {field_id} never reached {status}");
    }

    /// Against the dev MQTT broker and ScyllaDB with the schema applied; run with `make it`.
    #[tokio::test]
    #[ignore = "needs MQTT and ScyllaDB with the schema applied: run `make it`"]
    async fn sends_retries_and_records_valve_answers() {
        let cfg = Config::from_lookup(
            farm_common::Uses {
                mqtt: true,
                nats: false,
            },
            |key| match key {
                "DB_TIMEOUT_MS" => std::env::var(key).ok().or_else(|| Some("5000".into())),
                _ => std::env::var(key).ok(),
            },
        )
        .expect("config");
        let store = Store::connect(&cfg).await.expect("connect");
        let notes = Arc::new(Recorder::default());
        let timing = Timing {
            retry_every: Duration::from_millis(300),
            ack_timeout: Duration::from_secs(1),
            expires_in: chrono::Duration::seconds(4),
        };
        let valves = Valves::connect(
            &cfg,
            format!("engine-test-{}", Uuid::new_v4().simple()),
            store.clone(),
            notes.clone(),
            timing,
        );
        tokio::time::timeout(Duration::from_secs(10), valves.ready())
            .await
            .expect("subscribed to acks");
        let farmer = Some(Uuid::new_v4());
        let command = |field_id, farm_id, device_id| Command {
            cmd_id: farm_common::db::new_timeuuid(),
            field_id,
            farm_id,
            device_id,
            farmer_id: farmer,
            litres: 1200.0,
        };
        let today = Utc::now().date_naive();

        // 1. The first command is lost; the retry (same cmd_id) is answered.
        let (field, farm, valve) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let got = fake_valve(
            &cfg,
            farm,
            valve,
            vec![None, Some(("done", Some(1185.0), valve))],
        )
        .await;
        let cmd = command(field, farm, valve);
        valves.send(cmd.clone()).await.expect("send");
        let row = wait_for_status(&store, field, "done").await;
        assert_eq!(
            (row.cmd_id, row.attempts, row.litres_delivered),
            (cmd.cmd_id, 2, Some(1185.0))
        );
        let sent = lock(&got).clone();
        assert_eq!(sent.len(), 2);
        assert!(
            sent.iter()
                .all(|c| c.cmd_id == cmd.cmd_id && c.litres == 1200.0)
        );
        assert!(sent[0].expires_at > Utc::now().timestamp());
        assert_eq!(
            store.water_used(field, today).await.expect("water"),
            1185.0,
            "counts towards the cap"
        );

        // 2. Silence: no_ack and an alert after the timeout; a late "done" still counts.
        let (field, farm, valve) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let _got = fake_valve(&cfg, farm, valve, vec![]).await;
        let cmd = command(field, farm, valve);
        valves.send(cmd.clone()).await.expect("send");
        let row = wait_for_status(&store, field, "no_ack").await;
        assert!(
            row.attempts >= 3,
            "sent every 300 ms for 1 s: {}",
            row.attempts
        );
        assert!(lock(&notes.0).contains(&"Valve not responding".to_owned()));
        assert_eq!(store.water_used(field, today).await.expect("water"), 0.0);
        let late = AsyncClient::new(
            MqttOptions::new(format!("late-{valve}"), &cfg.mqtt_host, cfg.mqtt_port),
            4,
        );
        let (late_client, mut late_events) = late;
        tokio::spawn(async move { while late_events.poll().await.is_ok() {} });
        late_client
            .publish(
                format!("farm/{farm}/device/{valve}/ack"),
                QoS::AtLeastOnce,
                false,
                serde_json::to_vec(&AckPayload {
                    cmd_id: cmd.cmd_id,
                    status: "done".into(),
                    litres_delivered: None,
                })
                .expect("json"),
            )
            .await
            .expect("publish");
        wait_for_status(&store, field, "done").await;
        assert_eq!(store.water_used(field, today).await.expect("water"), 1200.0);
        assert!(lock(&notes.0).contains(&"Watering confirmed".to_owned()));

        // 3. The valve refuses: recorded and the farmer is alerted.
        let (field, farm, valve) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let _got = fake_valve(&cfg, farm, valve, vec![Some(("jammed", Some(0.0), valve))]).await;
        valves
            .send(command(field, farm, valve))
            .await
            .expect("send");
        let row = wait_for_status(&store, field, "failed").await;
        assert_eq!(row.attempts, 1);
        assert!(lock(&notes.0).contains(&"Valve did not water".to_owned()));
        assert_eq!(store.water_used(field, today).await.expect("water"), 0.0);

        // 4. An ack from another device is ignored.
        let (field, farm, valve) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let _got = fake_valve(
            &cfg,
            farm,
            valve,
            vec![Some(("done", None, Uuid::new_v4()))],
        )
        .await;
        valves
            .send(command(field, farm, valve))
            .await
            .expect("send");
        wait_for_status(&store, field, "no_ack").await;
    }
}
