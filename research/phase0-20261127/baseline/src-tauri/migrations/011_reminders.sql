-- P5: one-shot local desktop reminders. The model never waits for time; a
-- Windows scheduled task (UUID and DB directory only, never reminder text)
-- launches a fresh Hino process that validates, atomically marks fired and
-- shows a dialog. Bot/conversation deletion cascades; persona edits cancel
-- in-flight creation; privacy epoch changes void reminder content.
CREATE TABLE reminders(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message TEXT NOT NULL,
  at TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('creating','scheduled','fired','cancelled','failed')),
  privacy_epoch INTEGER NOT NULL,
  error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX reminders_by_bot ON reminders(bot_id,created_at);
CREATE TRIGGER cancel_reminder_persona AFTER UPDATE OF name,persona ON bots
WHEN OLD.name<>NEW.name OR OLD.persona<>NEW.persona
BEGIN UPDATE reminders SET status='cancelled',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE bot_id=NEW.id AND status IN ('creating','scheduled'); END;
CREATE TRIGGER cancel_reminder_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
WHEN OLD.privacy_epoch<>NEW.privacy_epoch
BEGIN UPDATE reminders SET status='cancelled',message='',at='',error=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE bot_id=NEW.bot_id; END;
