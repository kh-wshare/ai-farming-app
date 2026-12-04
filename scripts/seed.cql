-- Sample data for local development: one farmer, one farm, the three fields from the design,
-- and one soil sensor on North paddy. Safe to run more than once (fixed ids).

-- Sign in as the demo farmer with +1 555 555 0100 (a fictional number): farm-api logs the code.
INSERT INTO farm.users (user_id, phone, name, role, lang, created_at)
VALUES (11111111-1111-1111-1111-111111111111, '+15555550100', 'Demo farmer', 'farmer', 'en', toTimestamp(now()));
INSERT INTO farm.users_by_phone (phone, user_id)
VALUES ('+15555550100', 11111111-1111-1111-1111-111111111111);

-- Sign in to the web dashboard as the demo agronomist with +1 555 555 0101 (also fictional); they
-- advise the demo farm (FR-15).
INSERT INTO farm.users (user_id, phone, name, role, lang, created_at)
VALUES (44444444-4444-4444-4444-444444444444, '+15555550101', 'Demo agronomist', 'agronomist', 'en', toTimestamp(now()));
INSERT INTO farm.users_by_phone (phone, user_id)
VALUES ('+15555550101', 44444444-4444-4444-4444-444444444444);
INSERT INTO farm.advised_farms (agronomist_id, farm_id)
VALUES (44444444-4444-4444-4444-444444444444, 22222222-2222-2222-2222-222222222222);

INSERT INTO farm.farms_by_owner (owner_id, farm_id, name)
VALUES (11111111-1111-1111-1111-111111111111, 22222222-2222-2222-2222-222222222222, 'Demo farm');

INSERT INTO farm.fields_by_farm (farm_id, field_id, name, crop, area_ha, boundary)
VALUES (22222222-2222-2222-2222-222222222222, 33333333-3333-3333-3333-333333333301, 'North paddy', 'rice', 2.1,
  '[[104.92,11.56],[104.9213,11.56],[104.9213,11.5613],[104.92,11.5613]]');
INSERT INTO farm.fields_by_farm (farm_id, field_id, name, crop, area_ha, boundary)
VALUES (22222222-2222-2222-2222-222222222222, 33333333-3333-3333-3333-333333333302, 'River plot', 'rice', 1.4,
  '[[104.923,11.556],[104.9241,11.556],[104.9241,11.5571],[104.923,11.5571]]');
INSERT INTO farm.fields_by_farm (farm_id, field_id, name, crop, area_ha, boundary)
VALUES (22222222-2222-2222-2222-222222222222, 33333333-3333-3333-3333-333333333303, 'Vegetable garden', 'chili', 0.3,
  '[[104.918,11.5625],[104.9185,11.5625],[104.9185,11.563],[104.918,11.563]]');

INSERT INTO farm.field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, region_id, soil_moisture,
  automation_enabled, auto_threshold, max_litres_day, thresholds)
VALUES (33333333-3333-3333-3333-333333333301, 22222222-2222-2222-2222-222222222222, 11111111-1111-1111-1111-111111111111,
  'rice', 'tillering', '115:1049', '11:104', 18.0, false, 0.85, 1050000, {'moisture_low': 25.0, 'moisture_high': 35.0});
INSERT INTO farm.field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, region_id, soil_moisture,
  automation_enabled, auto_threshold, max_litres_day, thresholds)
VALUES (33333333-3333-3333-3333-333333333302, 22222222-2222-2222-2222-222222222222, 11111111-1111-1111-1111-111111111111,
  'rice', 'heading', '115:1049', '11:104', 34.0, false, 0.85, 700000, {'moisture_low': 25.0, 'moisture_high': 35.0});
INSERT INTO farm.field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, region_id, soil_moisture,
  automation_enabled, auto_threshold, max_litres_day, thresholds)
VALUES (33333333-3333-3333-3333-333333333303, 22222222-2222-2222-2222-222222222222, 11111111-1111-1111-1111-111111111111,
  'chili', 'flowering', '115:1049', '11:104', 24.0, false, 0.85, 150000, {'moisture_low': 22.0, 'moisture_high': 32.0});

INSERT INTO farm.devices (device_id, field_id, kind, created_at)
VALUES (44444444-4444-4444-4444-444444444401, 33333333-3333-3333-3333-333333333301, 'soil', toTimestamp(now()));
INSERT INTO farm.devices_by_field (field_id, device_id, kind)
VALUES (33333333-3333-3333-3333-333333333301, 44444444-4444-4444-4444-444444444401, 'soil');
INSERT INTO farm.fields_by_cell (grid_cell, field_id) VALUES ('115:1049', 33333333-3333-3333-3333-333333333301);
INSERT INTO farm.fields_by_cell (grid_cell, field_id) VALUES ('115:1049', 33333333-3333-3333-3333-333333333302);
INSERT INTO farm.fields_by_cell (grid_cell, field_id) VALUES ('115:1049', 33333333-3333-3333-3333-333333333303);
-- Listed for the weather puller (`make weather`); 115:1049 is near Phnom Penh.
-- Shard 6 = farm_common::grid::cell_shard("115:1049") (pinned by a unit test).
INSERT INTO farm.weather_cells (shard, grid_cell) VALUES (6, '115:1049');
