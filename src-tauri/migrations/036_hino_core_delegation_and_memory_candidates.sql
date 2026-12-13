-- Preserve legacy agent_task classifications. New ordinary sub-Bot chats have their own kind.
ALTER TABLE conversations ADD COLUMN next_session_kind TEXT NOT NULL DEFAULT 'hino_personal'
  CHECK(next_session_kind IN ('hino_personal', 'bot_personal', 'agent_task'));
UPDATE conversations SET next_session_kind = session_kind;
ALTER TABLE conversations DROP COLUMN session_kind;
ALTER TABLE conversations RENAME COLUMN next_session_kind TO session_kind;

CREATE TABLE IF NOT EXISTS delegated_tasks (
  id TEXT PRIMARY KEY,
  parent_conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  child_conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
  child_run_id TEXT,
  title TEXT NOT NULL,
  prompt TEXT NOT NULL,
  workspace TEXT,
  agent_model_id TEXT REFERENCES agent_models(id) ON DELETE SET NULL,
  status TEXT NOT NULL DEFAULT 'queued'
    CHECK(status IN ('queued', 'running', 'complete', 'failed', 'stopped')),
  summary_text TEXT NOT NULL DEFAULT '',
  error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  completed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_delegated_tasks_parent
  ON delegated_tasks(parent_conversation_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_delegated_tasks_child ON delegated_tasks(child_conversation_id);

CREATE TABLE IF NOT EXISTS memory_candidates (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL DEFAULT 'hino' REFERENCES bots(id) ON DELETE CASCADE,
  source_task_id TEXT REFERENCES delegated_tasks(id) ON DELETE CASCADE,
  source_conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
  content TEXT NOT NULL,
  source_label TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK(status IN ('pending', 'approved', 'dismissed')),
  baishou_memory_id TEXT,
  created_at TEXT NOT NULL,
  reviewed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_memory_candidates_bot_status
  ON memory_candidates(bot_id, status, created_at DESC);
