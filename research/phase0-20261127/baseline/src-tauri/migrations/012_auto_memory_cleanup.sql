-- Native auto-memory belongs to a Bot. Forget/bot deletion must remove that Bot's
-- model-written copy before it can be injected into a later turn.
CREATE TABLE agent_auto_memory_cleanup(
  bot_id TEXT PRIMARY KEY
);
CREATE TRIGGER clean_auto_memory_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
WHEN OLD.privacy_epoch<>NEW.privacy_epoch
BEGIN INSERT OR IGNORE INTO agent_auto_memory_cleanup(bot_id) VALUES(NEW.bot_id); END;
CREATE TRIGGER clean_auto_memory_bot BEFORE DELETE ON bots
BEGIN INSERT OR IGNORE INTO agent_auto_memory_cleanup(bot_id) VALUES(OLD.id); END;
