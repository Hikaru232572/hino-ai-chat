ALTER TABLE agent_models ADD COLUMN effort TEXT;
CREATE UNIQUE INDEX magpie_model_origin ON agent_models(base_url, model_id) WHERE provider='magpie';

CREATE TABLE magpie_gateway(
  singleton INTEGER PRIMARY KEY CHECK(singleton=1),
  revision INTEGER NOT NULL DEFAULT 0,
  manual_url TEXT,
  key_blob BLOB NOT NULL DEFAULT X'',
  catalog_url TEXT,
  catalog_version TEXT,
  refreshed_at TEXT,
  catalog_json TEXT NOT NULL DEFAULT '[]'
);
INSERT INTO magpie_gateway(singleton) VALUES(1);
