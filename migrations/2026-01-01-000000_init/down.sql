DROP TABLE IF EXISTS audit_log;
DROP TABLE IF EXISTS seed_state;
DROP TABLE IF EXISTS schema_version;
-- Extensions are left in place: dropping them would break any other database
-- objects that reference them, and pgcrypto/btree_gist are cheap.
