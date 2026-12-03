-- V004: the grid cells that have fields, so the weather puller (FR-05) knows which forecasts to
-- pull. Written by farm-api when it creates a field. Sharded by farm_common::grid::cell_shard
-- (16 shards) so no partition grows with the number of cells.
CREATE TABLE IF NOT EXISTS weather_cells (
  shard     int,
  grid_cell text,
  PRIMARY KEY (shard, grid_cell)
);
