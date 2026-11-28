-- P4: durable Codex delegation records. One row per accepted task; the
-- serial worker claims the oldest queued row and reports back to the fixed
-- original conversation. Bot/conversation deletion cascades; persona edits
-- cancel in-flight work; privacy epoch changes void task content so tools
-- cannot restore forgotten material.
CREATE TABLE codex_tasks(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  task TEXT NOT NULL,
  project_path TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('queued','running','completed','failed','interrupted','cancelled')),
  privacy_epoch INTEGER NOT NULL,
  result TEXT,
  report TEXT,
  error TEXT,
  message_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX codex_tasks_by_bot ON codex_tasks(bot_id,created_at);
CREATE TRIGGER cancel_codex_persona AFTER UPDATE OF name,persona ON bots
WHEN OLD.name<>NEW.name OR OLD.persona<>NEW.persona
BEGIN UPDATE codex_tasks SET status='cancelled',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE bot_id=NEW.id AND status IN ('queued','running'); END;
CREATE TRIGGER cancel_codex_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
WHEN OLD.privacy_epoch<>NEW.privacy_epoch
BEGIN UPDATE codex_tasks SET status='cancelled',task='',result=NULL,report=NULL,error=NULL,project_path='',message_id=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE bot_id=NEW.bot_id; END;
