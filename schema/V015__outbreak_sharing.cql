-- V015: outbreaks shared with nearby fields (card #30). The crop an outbreak was found on, so
-- loops warn only fields growing it; and per field, the pests its farmer was warned about
-- (lower-case pest -> when), so each pest is warned about once.
ALTER TABLE outbreaks_by_region ADD crop text;
ALTER TABLE field_state ADD outbreak_alerts map<text, timestamp>;
