-- Phase 2: identity, RBAC, refresh-token families, login attempts, lockouts.
--
-- All seven operational roles defined by the resolution map exist as data,
-- not as schema. The permission grid is also data so future deployments can
-- adjust authority without a code release; the seed routine maintains the
-- shipped baseline.

-- ---------------------------------------------------------------------------
-- 1. Users
-- ---------------------------------------------------------------------------
CREATE TABLE users (
    id                  BIGSERIAL PRIMARY KEY,
    username            TEXT NOT NULL,
    email               TEXT NOT NULL,
    password_hash       TEXT NOT NULL,
    full_name           TEXT NOT NULL DEFAULT '',
    -- AES-256-GCM ciphertext of personnel-sensitive payload (PII). NULL
    -- until the first encrypted attribute is written by Phase 2+.
    encrypted_payload   BYTEA NULL,
    encrypted_nonce     BYTEA NULL,
    key_version         INTEGER NULL,
    is_active           BOOLEAN NOT NULL DEFAULT TRUE,
    last_login_at       TIMESTAMPTZ NULL,
    failed_attempts     INTEGER NOT NULL DEFAULT 0,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by          BIGINT NULL,
    updated_by          BIGINT NULL,
    deleted_at          TIMESTAMPTZ NULL,
    version             BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT users_username_unique UNIQUE (username),
    CONSTRAINT users_email_unique UNIQUE (email),
    CONSTRAINT users_username_format CHECK (char_length(username) BETWEEN 3 AND 64),
    CONSTRAINT users_encrypted_columns_consistent CHECK (
        (encrypted_payload IS NULL AND encrypted_nonce IS NULL AND key_version IS NULL)
     OR (encrypted_payload IS NOT NULL AND encrypted_nonce IS NOT NULL AND key_version IS NOT NULL)
    )
);

CREATE INDEX users_active_idx ON users (id) WHERE deleted_at IS NULL AND is_active;
CREATE INDEX users_username_active_idx ON users (lower(username)) WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- 2. Roles
-- ---------------------------------------------------------------------------
CREATE TABLE roles (
    id                  BIGSERIAL PRIMARY KEY,
    code                TEXT NOT NULL,
    name                TEXT NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    is_system_managed   BOOLEAN NOT NULL DEFAULT TRUE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at          TIMESTAMPTZ NULL,
    version             BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT roles_code_unique UNIQUE (code),
    CONSTRAINT roles_code_format CHECK (code ~ '^[A-Z][A-Za-z0-9]+$')
);

-- ---------------------------------------------------------------------------
-- 3. Role permissions and user-role assignments
-- ---------------------------------------------------------------------------
CREATE TABLE role_permissions (
    role_id             BIGINT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission          TEXT NOT NULL,
    granted_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (role_id, permission),
    CONSTRAINT role_permissions_format CHECK (permission ~ '^[a-z_]+:[a-z_]+$')
);

CREATE TABLE user_roles (
    id                  BIGSERIAL PRIMARY KEY,
    user_id             BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id             BIGINT NOT NULL REFERENCES roles(id) ON DELETE RESTRICT,
    plant_scope         BIGINT NULL,   -- NULL = enterprise-wide; FK to plants added in Phase 3.
    assigned_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    assigned_by         BIGINT NULL
);

-- Prevent duplicate role grants. Two partial uniques cover the NULL vs
-- non-NULL plant_scope cases because the SQL standard treats NULL as
-- "unknown" and therefore non-unique by default.
CREATE UNIQUE INDEX user_roles_enterprise_unique
    ON user_roles (user_id, role_id)
    WHERE plant_scope IS NULL;
CREATE UNIQUE INDEX user_roles_scoped_unique
    ON user_roles (user_id, role_id, plant_scope)
    WHERE plant_scope IS NOT NULL;
CREATE INDEX user_roles_user_idx ON user_roles (user_id);

-- ---------------------------------------------------------------------------
-- 4. Refresh-token families with single-use rotation
--
-- Each issued refresh token belongs to a `family_id`. When a refresh token
-- is exchanged the row is marked `revoked_at` and a new token in the same
-- family is issued. Replay of a revoked token in an active family means
-- token theft; the service revokes the entire family.
-- ---------------------------------------------------------------------------
CREATE TABLE refresh_tokens (
    id                  BIGSERIAL PRIMARY KEY,
    family_id           UUID NOT NULL,
    user_id             BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash          TEXT NOT NULL,
    issued_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at          TIMESTAMPTZ NOT NULL,
    revoked_at          TIMESTAMPTZ NULL,
    revoke_reason       TEXT NULL,
    replaced_by_id      BIGINT NULL REFERENCES refresh_tokens(id) ON DELETE SET NULL,
    user_agent          TEXT NULL,
    ip_address          TEXT NULL,
    CONSTRAINT refresh_tokens_hash_unique UNIQUE (token_hash)
);

CREATE INDEX refresh_tokens_user_idx ON refresh_tokens (user_id);
CREATE INDEX refresh_tokens_family_idx ON refresh_tokens (family_id);
CREATE INDEX refresh_tokens_expires_idx ON refresh_tokens (expires_at) WHERE revoked_at IS NULL;

-- ---------------------------------------------------------------------------
-- 5. Login attempts (sliding window for lockout calculation)
-- ---------------------------------------------------------------------------
CREATE TABLE login_attempts (
    id                  BIGSERIAL PRIMARY KEY,
    username_attempted  TEXT NOT NULL,
    user_id             BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    attempted_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    succeeded           BOOLEAN NOT NULL,
    ip_address          TEXT NULL,
    user_agent          TEXT NULL,
    failure_reason      TEXT NULL
);

CREATE INDEX login_attempts_username_recent ON login_attempts (lower(username_attempted), attempted_at DESC);
CREATE INDEX login_attempts_attempted_brin ON login_attempts USING BRIN (attempted_at);

-- ---------------------------------------------------------------------------
-- 6. Account lockouts
-- ---------------------------------------------------------------------------
CREATE TABLE account_lockouts (
    id                  BIGSERIAL PRIMARY KEY,
    user_id             BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    locked_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    unlocks_at          TIMESTAMPTZ NOT NULL,
    released_at         TIMESTAMPTZ NULL,
    released_by         BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    reason              TEXT NOT NULL DEFAULT 'failed_login_threshold'
);

CREATE INDEX account_lockouts_active_idx ON account_lockouts (user_id) WHERE released_at IS NULL;

-- ---------------------------------------------------------------------------
-- 7. Bump schema_version
-- ---------------------------------------------------------------------------
UPDATE schema_version
   SET description = 'phase-2 identity & rbac', applied_at = NOW()
 WHERE id = 1;
