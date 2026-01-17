DROP TABLE IF EXISTS work_center_shifts;
DROP TABLE IF EXISTS shifts;
DROP TABLE IF EXISTS work_centers;
DROP TABLE IF EXISTS production_lines;
DROP TABLE IF EXISTS bin_locations;
DROP TABLE IF EXISTS warehouses;
ALTER TABLE user_roles DROP CONSTRAINT IF EXISTS user_roles_plant_scope_fk;
DROP TABLE IF EXISTS plants;
