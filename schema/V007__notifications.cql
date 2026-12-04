-- V007: push notifications and the SMS fallback (FR-12).

-- When the farmer's app last fetched the feed. More than 6 hours ago: notifications also go by SMS.
ALTER TABLE users ADD last_sync_at timestamp;

-- FCM registration tokens, one row per phone the user is signed in on. The app registers its
-- token at every start, which renews the TTL. Tokens of phones not used for 60 days expire, and
-- FCM's "unregistered" answer deletes one at once.
CREATE TABLE IF NOT EXISTS push_tokens (
  user_id    uuid,
  device_token text,  -- "token" is a CQL keyword
  platform   text,    -- android | ios
  updated_at timestamp,
  PRIMARY KEY (user_id, device_token)
) WITH default_time_to_live = 5184000;

-- Notifications delivered to a farmer, newest first: the per-farmer rate limit counts the last
-- hour (one or two partitions), and support can see what was sent. Kept 30 days.
CREATE TABLE IF NOT EXISTS notifications_by_farmer (
  farmer_id uuid,
  day       date,
  sent_at   timeuuid,
  channels  text,       -- push | sms | push,sms
  severity  text,       -- normal | severe
  title     text,
  PRIMARY KEY ((farmer_id, day), sent_at)
) WITH CLUSTERING ORDER BY (sent_at DESC)
  AND default_time_to_live = 2592000;
