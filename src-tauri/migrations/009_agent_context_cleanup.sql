-- Keep an ownership/cleanup journal after bindings and user objects disappear.
CREATE TABLE agent_contexts(
  session_id TEXT PRIMARY KEY,
  conversation_id TEXT NOT NULL,
  bot_id TEXT NOT NULL,
  persona_digest TEXT NOT NULL,
  privacy_epoch INTEGER NOT NULL,
  pending_cleanup INTEGER NOT NULL DEFAULT 0 CHECK(pending_cleanup IN (0,1))
);
CREATE INDEX agent_contexts_by_bot ON agent_contexts(bot_id);
CREATE TRIGGER clean_agent_persona AFTER UPDATE OF name,persona ON bots
WHEN OLD.name<>NEW.name OR OLD.persona<>NEW.persona
BEGIN UPDATE agent_contexts SET pending_cleanup=1 WHERE bot_id=NEW.id; END;
CREATE TRIGGER clean_agent_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
WHEN OLD.privacy_epoch<>NEW.privacy_epoch
BEGIN UPDATE agent_contexts SET pending_cleanup=1 WHERE bot_id=NEW.bot_id; END;
CREATE TRIGGER clean_agent_conversation BEFORE DELETE ON conversations
BEGIN UPDATE agent_contexts SET pending_cleanup=1 WHERE conversation_id=OLD.id; END;
CREATE TRIGGER clean_agent_bot BEFORE DELETE ON bots
BEGIN UPDATE agent_contexts SET pending_cleanup=1 WHERE bot_id=OLD.id; END;
-- P1 had no ownership journal for stopped/deleted sessions. Retire its dedicated
-- Hino workspace transcripts once; the next turn rebuilds from approved Hino data.
DELETE FROM agent_sessions;
INSERT INTO settings(key,value) VALUES('agent_legacy_cleanup','pending');
