CREATE TABLE provider_connections (
    provider_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    model_type TEXT NOT NULL CHECK(model_type IN ('openai', 'anthropic')),
    base_url TEXT NOT NULL,
    use_full_url INTEGER NOT NULL DEFAULT 0 CHECK(use_full_url IN (0, 1)),
    api_key TEXT NOT NULL,
    custom_headers_enabled INTEGER NOT NULL DEFAULT 0 CHECK(custom_headers_enabled IN (0, 1)),
    custom_headers_json TEXT NOT NULL DEFAULT '{}',
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

ALTER TABLE model_configs ADD COLUMN provider_id TEXT REFERENCES provider_connections(provider_id) ON DELETE RESTRICT;
CREATE INDEX model_configs_provider ON model_configs(provider_id);

INSERT INTO provider_connections(
    provider_id, name, model_type, base_url, use_full_url, api_key,
    custom_headers_enabled, custom_headers_json, created_at_ms, updated_at_ms
)
SELECT
    'provider:legacy-' || model_hash,
    COALESCE(NULLIF(group_name, ''), model_hash),
    model_type,
    base_url,
    use_full_url,
    api_key,
    custom_headers_enabled,
    custom_headers_json,
    created_at_ms,
    updated_at_ms
FROM model_configs
WHERE provider_id IS NULL;

UPDATE model_configs
SET provider_id = 'provider:legacy-' || model_hash
WHERE provider_id IS NULL;
