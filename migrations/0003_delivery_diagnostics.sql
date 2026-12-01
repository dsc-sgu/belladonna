ALTER TABLE delivery_operations
ADD COLUMN diagnostic_json TEXT CHECK (diagnostic_json IS NULL OR json_valid(diagnostic_json));
