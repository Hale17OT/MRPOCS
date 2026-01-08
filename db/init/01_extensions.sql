-- Cluster-level extensions installed once at first Postgres boot.
-- Each is a no-op if already present, so subsequent boots are harmless.

CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS btree_gist;
