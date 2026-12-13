CREATE TABLE IF NOT EXISTS bot_automations (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  prompt TEXT NOT NULL,
  schedule_kind TEXT NOT NULL CHECK(schedule_kind IN ('once', 'interval', 'daily')),
  schedule_value TEXT NOT NULL,
  workspace TEXT,
  agent_model_id TEXT REFERENCES agent_models(id) ON DELETE SET NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  next_run_at TEXT,
  last_run_at TEXT,
  last_status TEXT NOT NULL DEFAULT 'idle'
    CHECK(last_status IN ('idle', 'running', 'complete', 'failed', 'stopped')),
  last_error TEXT,
  last_conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bot_automations_due ON bot_automations(enabled, next_run_at);

CREATE TABLE IF NOT EXISTS automation_runs (
  id TEXT PRIMARY KEY,
  automation_id TEXT NOT NULL REFERENCES bot_automations(id) ON DELETE CASCADE,
  conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
  status TEXT NOT NULL CHECK(status IN ('running', 'complete', 'failed', 'stopped')),
  summary_text TEXT NOT NULL DEFAULT '',
  error TEXT,
  started_at TEXT NOT NULL,
  completed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_automation_runs_order ON automation_runs(automation_id, started_at DESC);
