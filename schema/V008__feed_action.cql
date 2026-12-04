-- V008: what a feed item asks for, so the app can show it as an icon (FR-09, NFR-14).

-- irrigate (water now) | auto (watering automatically) | wait (no watering needed).
-- Empty on items written before V008: the app then shows the title only.
ALTER TABLE feed_by_farmer ADD action text;
-- Litres to give, for irrigate and auto.
ALTER TABLE feed_by_farmer ADD litres float;
