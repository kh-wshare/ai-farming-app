-- V009: who a push token belongs to now (FR-12, NFR-10).

-- A push token identifies one app install on one phone, so it belongs to one user at a time: the
-- last one to register it. When another user registers a token, the API takes it from the
-- previous owner. Otherwise a phone signed out with an expired session (which cannot remove its
-- token) would keep getting the first user's notifications after someone else signs in on it.
-- Same 60-day TTL as push_tokens, renewed by the same registration.
--
-- Tokens registered before V009 have no row here until their app next starts and registers again.
CREATE TABLE IF NOT EXISTS push_token_owner (
  device_token text PRIMARY KEY,
  user_id      uuid,
  updated_at   timestamp
) WITH default_time_to_live = 5184000;
