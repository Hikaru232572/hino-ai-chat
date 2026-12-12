ALTER TABLE agent_models ADD COLUMN endpoint_tier TEXT NOT NULL DEFAULT 'anthropic_official'
  CHECK(endpoint_tier IN ('anthropic_official','custom_gateway','openai_experimental'));
ALTER TABLE agent_models ADD COLUMN auth_mode TEXT NOT NULL DEFAULT 'x-api-key'
  CHECK(auth_mode IN ('x-api-key','bearer'));
ALTER TABLE agent_models ADD COLUMN alias_opus TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_models ADD COLUMN alias_sonnet TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_models ADD COLUMN alias_haiku TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_models ADD COLUMN alias_subagent TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_models ADD COLUMN alias_small_fast TEXT NOT NULL DEFAULT '';
ALTER TABLE agent_models ADD COLUMN declared_vision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_models ADD COLUMN declared_image_gen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_models ADD COLUMN declared_thinking INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS agent_model_verifications (
  id TEXT PRIMARY KEY,
  model_entry_id TEXT NOT NULL REFERENCES agent_models(id) ON DELETE CASCADE,
  provider TEXT NOT NULL,
  base_url TEXT NOT NULL,
  model_id TEXT NOT NULL,
  endpoint_tier TEXT NOT NULL,
  auth_mode TEXT NOT NULL,
  sdk_version TEXT NOT NULL,
  overall_status TEXT NOT NULL,
  checks_json TEXT NOT NULL,
  tested_at TEXT NOT NULL,
  -- Keep history while invalidating results after a DPAPI key change.
  binding TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_agent_model_verifications_entry
  ON agent_model_verifications(model_entry_id, tested_at DESC);

ALTER TABLE conversations ADD COLUMN agent_model_id TEXT REFERENCES agent_models(id) ON DELETE SET NULL;
