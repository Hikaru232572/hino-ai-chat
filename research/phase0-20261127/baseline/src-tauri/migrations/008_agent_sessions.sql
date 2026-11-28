CREATE TABLE agent_sessions(
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL UNIQUE,
  persona_digest TEXT NOT NULL,
  privacy_epoch INTEGER NOT NULL
);
CREATE TRIGGER invalidate_agent_persona AFTER UPDATE OF name,persona ON bots
WHEN OLD.name<>NEW.name OR OLD.persona<>NEW.persona
BEGIN DELETE FROM agent_sessions WHERE bot_id=NEW.id; END;
CREATE TRIGGER invalidate_agent_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
WHEN OLD.privacy_epoch<>NEW.privacy_epoch
BEGIN DELETE FROM agent_sessions WHERE bot_id=NEW.bot_id; END;
