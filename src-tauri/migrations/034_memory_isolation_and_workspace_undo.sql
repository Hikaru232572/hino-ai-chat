ALTER TABLE bots ADD COLUMN memory_mode TEXT NOT NULL DEFAULT 'session_only'
  CHECK(memory_mode IN ('baishou', 'session_only'));
UPDATE bots SET memory_mode = 'baishou' WHERE id = 'hino';

ALTER TABLE conversations ADD COLUMN session_kind TEXT NOT NULL DEFAULT 'hino_personal'
  CHECK(session_kind IN ('hino_personal', 'agent_task'));
UPDATE conversations SET session_kind = 'agent_task' WHERE bot_id <> 'hino';

CREATE TABLE IF NOT EXISTS workspace_undo_records (
  id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL UNIQUE REFERENCES agent_runs(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  workspace_root TEXT NOT NULL,
  mode TEXT NOT NULL CHECK(mode IN ('git', 'snapshot')),
  git_head TEXT,
  status TEXT NOT NULL CHECK(status IN ('recording', 'ready', 'reverted', 'conflict', 'unavailable')),
  summary_json TEXT NOT NULL,
  reverted_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_workspace_undo_conversation
  ON workspace_undo_records(conversation_id, created_at DESC);
