-- V012: the agronomist's review queue and overrides (FR-15).

-- Decisions waiting for an agronomist, one partition per farm (an agronomist reads the farms they
-- advise, advised_farms). The engine adds watering advice under 0.7 confidence; farm-api adds
-- advice a farmer rejected with a note. An override removes the row; unreviewed rows expire.
CREATE TABLE IF NOT EXISTS review_by_farm (
  farm_id     uuid,
  decision_id timeuuid,
  field_id    uuid,
  farmer_id   uuid,
  why         text,   -- low_confidence | farmer_reported
  note        text,   -- the farmer's note, for farmer_reported
  title       text,
  reason      text,
  confidence  float,
  PRIMARY KEY (farm_id, decision_id)
) WITH CLUSTERING ORDER BY (decision_id DESC)
  AND default_time_to_live = 1209600;

-- Every agronomist override, with who and why (audit, tech spec §10). Kept as long as the
-- decision log (2 years).
CREATE TABLE IF NOT EXISTS decision_overrides (
  field_id      uuid,
  decision_id   timeuuid,
  agronomist_id uuid,
  action        text,   -- approve | change
  advice        text,   -- the new advice, for change
  note          text,
  at            timestamp,
  PRIMARY KEY (field_id, decision_id)
) WITH default_time_to_live = 63072000;
