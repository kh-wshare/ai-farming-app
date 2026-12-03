-- V002: phone sign-in (FR-01). One-time codes and refresh tokens; users stay in V001's
-- users / users_by_phone. Both tables are low traffic and use lightweight transactions
-- (attempt counting, single-use tokens), which tech spec §4.3 allows off the hot path.

-- The current sign-in code per phone (E.164). Only an HMAC of the code is stored.
-- Rows are written with USING TTL (code lifetime); the default is a backstop.
CREATE TABLE IF NOT EXISTS otp_codes (
  phone     text PRIMARY KEY,
  code_hash text,
  attempts  int,
  sent_at   timestamp
) WITH default_time_to_live = 600;

-- Refresh tokens by SHA-256 of the token. Single use: refreshing deletes the row
-- (DELETE … IF EXISTS) and issues a new token. Written with USING TTL (token lifetime).
CREATE TABLE IF NOT EXISTS refresh_tokens (
  token_hash text PRIMARY KEY,
  user_id    uuid,
  issued_at  timestamp,
  expires_at timestamp
) WITH default_time_to_live = 2592000;
