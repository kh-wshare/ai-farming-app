-- V005: valve commands sent by the engine (FR-11, tech spec §6.1) and what the valve answered.
-- Written by farm-engine's valve path. One partition per field and month, newest first, like
-- decision_log. cmd_id is the decision_id that caused the command, so resending it is idempotent
-- for the valve and for this table. Kept 2 years with the decision log for the audit trail (NFR-12).
CREATE TABLE IF NOT EXISTS valve_commands (
  field_id         uuid,
  month            text,
  cmd_id           timeuuid,
  device_id        uuid,
  litres           float,
  status           text,      -- sent | done | failed | expired | no_ack
  attempts         int,
  sent_at          timestamp,
  expires_at       timestamp,
  acked_at         timestamp,
  litres_delivered float,
  PRIMARY KEY ((field_id, month), cmd_id)
) WITH CLUSTERING ORDER BY (cmd_id DESC)
  AND default_time_to_live = 63072000;
