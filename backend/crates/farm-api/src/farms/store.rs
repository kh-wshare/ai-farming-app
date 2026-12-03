//! Farms, fields and devices in ScyllaDB (tech spec §4.2 reference tables). Low traffic: every
//! statement uses `LOCAL_QUORUM`, so the app reads back what it just wrote.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, Utc};
use farm_common::db::{lwt, lwt_applied, prepare};
use scylla::{
    client::session::Session,
    statement::{Consistency, prepared::PreparedStatement},
};
use uuid::Uuid;

use super::{Farm, FieldDetails, FieldSettings, geo::Point};

#[derive(Clone)]
pub struct FarmStore {
    session: Arc<Session>,
    q: Arc<Statements>,
}

struct Statements {
    insert_farm: PreparedStatement,
    list_farms: PreparedStatement,
    get_farm: PreparedStatement,
    insert_field: PreparedStatement,
    insert_field_state: PreparedStatement,
    insert_field_cell: PreparedStatement,
    insert_weather_cell: PreparedStatement,
    list_fields: PreparedStatement,
    get_field: PreparedStatement,
    update_field: PreparedStatement,
    update_settings: PreparedStatement,
    get_device: PreparedStatement,
    claim_device: PreparedStatement,
    rekey_device: PreparedStatement,
    insert_device_by_field: PreparedStatement,
    list_devices: PreparedStatement,
    device_status: PreparedStatement,
}

/// A new field's first loop settings and location.
pub struct FieldStart<'a> {
    pub owner_id: Uuid,
    pub stage: &'a str,
    pub grid_cell: &'a str,
    pub auto_threshold: f32,
}

/// What pairing did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// The device was new and now belongs to the field.
    Paired,
    /// The device was already on this field; it has a new key.
    Rekeyed,
    /// The device belongs to another field.
    Taken,
}

/// A paired device with its latest status (FR-03).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Device {
    pub device_id: Uuid,
    pub kind: String,
    pub last_seen: Option<DateTime<Utc>>,
    pub battery: Option<f32>,
    pub firmware: Option<String>,
}

type FieldRow = (
    Uuid,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<NaiveDate>,
    Option<String>,
    Option<f32>,
    Option<String>,
);

const FIELD_COLUMNS: &str =
    "field_id, name, crop, variety, planting_date, soil_type, area_ha, boundary";

impl FarmStore {
    pub async fn prepare(session: Arc<Session>, timeout: Duration) -> Result<Self> {
        let s = &session;
        let t = timeout;
        let qr = Consistency::LocalQuorum;
        let q = Statements {
            insert_farm: prepare(s, t, qr, true,
                "INSERT INTO farms_by_owner (owner_id, farm_id, name) VALUES (?, ?, ?)").await?,
            list_farms: prepare(s, t, qr, true,
                "SELECT farm_id, name FROM farms_by_owner WHERE owner_id = ?").await?,
            get_farm: prepare(s, t, qr, true,
                "SELECT name FROM farms_by_owner WHERE owner_id = ? AND farm_id = ?").await?,
            insert_field: prepare(s, t, qr, true,
                "INSERT INTO fields_by_farm (farm_id, field_id, name, crop, variety, planting_date, \
                 soil_type, area_ha, boundary) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)").await?,
            insert_field_state: prepare(s, t, qr, true,
                "INSERT INTO field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, \
                 automation_enabled, auto_threshold, max_litres_day) \
                 VALUES (?, ?, ?, ?, ?, ?, false, ?, 0)").await?,
            insert_field_cell: prepare(s, t, qr, true,
                "INSERT INTO fields_by_cell (grid_cell, field_id) VALUES (?, ?)").await?,
            insert_weather_cell: prepare(s, t, qr, true,
                "INSERT INTO weather_cells (shard, grid_cell) VALUES (?, ?)").await?,
            list_fields: prepare(s, t, qr, true,
                &format!("SELECT {FIELD_COLUMNS} FROM fields_by_farm WHERE farm_id = ?")).await?,
            get_field: prepare(s, t, qr, true,
                &format!("SELECT {FIELD_COLUMNS} FROM fields_by_farm WHERE farm_id = ? AND field_id = ?")).await?,
            update_field: prepare(s, t, qr, true,
                "UPDATE fields_by_farm SET name = ?, crop = ?, variety = ?, planting_date = ?, \
                 soil_type = ? WHERE farm_id = ? AND field_id = ?").await?,
            update_settings: prepare(s, t, qr, true,
                "UPDATE field_state SET crop = ?, stage = ?, thresholds = ?, automation_enabled = ?, \
                 auto_threshold = ?, max_litres_day = ? WHERE field_id = ?").await?,
            get_device: prepare(s, t, qr, true,
                "SELECT field_id FROM devices WHERE device_id = ?").await?,
            claim_device: lwt(prepare(s, t, qr, false,
                "INSERT INTO devices (device_id, field_id, kind, key_hash, created_at) \
                 VALUES (?, ?, ?, ?, ?) IF NOT EXISTS").await?),
            rekey_device: lwt(prepare(s, t, qr, false,
                "UPDATE devices SET kind = ?, key_hash = ? WHERE device_id = ? IF field_id = ?").await?),
            insert_device_by_field: prepare(s, t, qr, true,
                "INSERT INTO devices_by_field (field_id, device_id, kind) VALUES (?, ?, ?)").await?,
            list_devices: prepare(s, t, qr, true,
                "SELECT device_id, kind FROM devices_by_field WHERE field_id = ?").await?,
            device_status: prepare(s, t, Consistency::LocalOne, true,
                "SELECT last_seen, battery, firmware FROM device_status WHERE device_id = ?").await?,
        };
        Ok(Self {
            session,
            q: Arc::new(q),
        })
    }

    pub async fn create_farm(&self, owner_id: Uuid, farm: &Farm) -> Result<()> {
        self.session
            .execute_unpaged(
                &self.q.insert_farm,
                (owner_id, farm.farm_id, farm.name.as_str()),
            )
            .await?;
        Ok(())
    }

    pub async fn farms(&self, owner_id: Uuid) -> Result<Vec<Farm>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.list_farms, (owner_id,))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<(Uuid, Option<String>)>()? {
            let (farm_id, name) = r?;
            out.push(Farm {
                farm_id,
                name: name.unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// The farm, if `owner_id` owns it.
    pub async fn farm(&self, owner_id: Uuid, farm_id: Uuid) -> Result<Option<Farm>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_farm, (owner_id, farm_id))
            .await?
            .into_rows_result()?;
        Ok(rows
            .maybe_first_row::<(Option<String>,)>()?
            .map(|(name,)| Farm {
                farm_id,
                name: name.unwrap_or_default(),
            }))
    }

    /// Writes the field's details, its loop state and its weather cell (and lists the cell for
    /// the weather puller). Every write is
    /// idempotent, so a retried create rewrites the same rows.
    pub async fn create_field(&self, d: &FieldDetails, start: &FieldStart<'_>) -> Result<()> {
        let boundary = serde_json::to_string(&d.boundary)?;
        let details = self.session.execute_unpaged(
            &self.q.insert_field,
            (
                d.farm_id,
                d.field_id,
                d.name.as_str(),
                d.crop.as_str(),
                d.variety.as_deref(),
                d.planting_date,
                d.soil_type.as_deref(),
                d.area_ha,
                boundary.as_str(),
            ),
        );
        let state = self.session.execute_unpaged(
            &self.q.insert_field_state,
            (
                d.field_id,
                d.farm_id,
                start.owner_id,
                d.crop.as_str(),
                start.stage,
                start.grid_cell,
                start.auto_threshold,
            ),
        );
        let cell = self
            .session
            .execute_unpaged(&self.q.insert_field_cell, (start.grid_cell, d.field_id));
        let listed = self.session.execute_unpaged(
            &self.q.insert_weather_cell,
            (
                farm_common::grid::cell_shard(start.grid_cell),
                start.grid_cell,
            ),
        );
        let (a, b, c, e) = tokio::join!(details, state, cell, listed);
        a?;
        b?;
        c?;
        e?;
        Ok(())
    }

    pub async fn fields(&self, farm_id: Uuid) -> Result<Vec<FieldDetails>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.list_fields, (farm_id,))
            .await?
            .into_rows_result()?;
        let mut out = Vec::new();
        for r in rows.rows::<FieldRow>()? {
            out.push(details(farm_id, r?)?);
        }
        Ok(out)
    }

    pub async fn field(&self, farm_id: Uuid, field_id: Uuid) -> Result<Option<FieldDetails>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.get_field, (farm_id, field_id))
            .await?
            .into_rows_result()?;
        rows.maybe_first_row::<FieldRow>()?
            .map(|r| details(farm_id, r))
            .transpose()
    }

    /// Writes a patched field. Only the columns a PATCH may change are written, so the
    /// engine's own columns in `field_state` (last decision, moisture) are never overwritten.
    pub async fn update_field(&self, d: &FieldDetails, s: &FieldSettings) -> Result<()> {
        let details = self.session.execute_unpaged(
            &self.q.update_field,
            (
                d.name.as_str(),
                d.crop.as_str(),
                d.variety.as_deref(),
                d.planting_date,
                d.soil_type.as_deref(),
                d.farm_id,
                d.field_id,
            ),
        );
        let settings = self.session.execute_unpaged(
            &self.q.update_settings,
            (
                s.crop.as_str(),
                s.stage.as_str(),
                &s.thresholds,
                s.automation_enabled,
                s.auto_threshold,
                s.max_litres_day,
                d.field_id,
            ),
        );
        let (a, b) = tokio::join!(details, settings);
        a?;
        b?;
        Ok(())
    }

    /// Pairs `device_id` with `field_id`, storing `key_hash`. Claims are LWTs, so a device is
    /// never on two fields.
    pub async fn pair_device(
        &self,
        device_id: Uuid,
        field_id: Uuid,
        kind: &str,
        key_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Pairing> {
        // Two tries: a lost race re-reads the row once and decides again.
        for _ in 0..2 {
            let current = self
                .session
                .execute_unpaged(&self.q.get_device, (device_id,))
                .await?
                .into_rows_result()?
                .maybe_first_row::<(Option<Uuid>,)>()?
                .map(|(f,)| f);
            let (applied, outcome) = match current {
                None => {
                    let r = self
                        .session
                        .execute_unpaged(
                            &self.q.claim_device,
                            (device_id, field_id, kind, key_hash, now),
                        )
                        .await?;
                    (lwt_applied(r)?, Pairing::Paired)
                }
                Some(Some(f)) if f == field_id => {
                    let r = self
                        .session
                        .execute_unpaged(
                            &self.q.rekey_device,
                            (kind, key_hash, device_id, field_id),
                        )
                        .await?;
                    (lwt_applied(r)?, Pairing::Rekeyed)
                }
                Some(_) => return Ok(Pairing::Taken),
            };
            if applied {
                self.session
                    .execute_unpaged(&self.q.insert_device_by_field, (field_id, device_id, kind))
                    .await?;
                return Ok(outcome);
            }
        }
        anyhow::bail!("device {device_id}: pairing kept racing another request")
    }

    pub async fn devices(&self, field_id: Uuid) -> Result<Vec<Device>> {
        let rows = self
            .session
            .execute_unpaged(&self.q.list_devices, (field_id,))
            .await?
            .into_rows_result()?;
        let paired: Vec<(Uuid, Option<String>)> = rows
            .rows::<(Uuid, Option<String>)>()?
            .collect::<Result<_, _>>()?;
        let lookups = paired.into_iter().map(|(device_id, kind)| async move {
            let status = self
                .session
                .execute_unpaged(&self.q.device_status, (device_id,))
                .await?
                .into_rows_result()?
                .maybe_first_row::<(Option<DateTime<Utc>>, Option<f32>, Option<String>)>()?;
            let (last_seen, battery, firmware) = status.unwrap_or_default();
            anyhow::Ok(Device {
                device_id,
                kind: kind.unwrap_or_default(),
                last_seen,
                battery,
                firmware,
            })
        });
        futures::future::try_join_all(lookups).await
    }
}

fn details(farm_id: Uuid, r: FieldRow) -> Result<FieldDetails> {
    let (field_id, name, crop, variety, planting_date, soil_type, area_ha, boundary) = r;
    let boundary: Vec<Point> = match boundary.as_deref() {
        None | Some("") => Vec::new(),
        Some(json) => serde_json::from_str(json)
            .with_context(|| format!("field {field_id}: boundary is not [[lon, lat], …]"))?,
    };
    Ok(FieldDetails {
        field_id,
        farm_id,
        name: name.unwrap_or_default(),
        crop: crop.unwrap_or_default(),
        variety,
        planting_date,
        soil_type,
        area_ha: area_ha.unwrap_or_default(),
        boundary,
    })
}
