-- Stage 3 global Agent model. All bots and conversations share one active model.
-- key_blob stays a Hino DPAPI blob; verified_at is set only by a real tool-call test.
CREATE TABLE agent_models(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  provider TEXT NOT NULL,
  base_url TEXT NOT NULL,
  model_id TEXT NOT NULL,
  key_blob BLOB NOT NULL DEFAULT X'',
  verified_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
