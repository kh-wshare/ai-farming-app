-- V013: outbreak reports for the agronomist's map (FR-15) and for sharing between nearby fields.
-- A region is a whole-degree square (farm_common::grid::region_of); `grid_cell` is the field's
-- 0.1° weather cell, the precision others see on the map. `source`: `agronomist` (confirmed by
-- an agronomist) or, once photo detection exists, `photo`.
ALTER TABLE outbreaks_by_region ADD grid_cell text;
ALTER TABLE outbreaks_by_region ADD source text;
ALTER TABLE outbreaks_by_region ADD reported_by uuid;
ALTER TABLE outbreaks_by_region ADD note text;
