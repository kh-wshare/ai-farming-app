-- V003: field details from FR-02 (variety, planting date, soil type). The boundary stays in
-- fields_by_farm.boundary as JSON: [[lon, lat], …], the ring's points in order.
ALTER TABLE fields_by_farm ADD variety text;
ALTER TABLE fields_by_farm ADD planting_date date;
ALTER TABLE fields_by_farm ADD soil_type text;
