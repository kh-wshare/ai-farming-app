-- V014: severe weather alerts (UC-4). Per field, the kinds of severe weather the farmer was told
-- about and when each event ends, so the loop tells them once per event (`storm`, `heavy_rain`,
-- `heat`).
ALTER TABLE field_state ADD weather_alerts map<text, timestamp>;
