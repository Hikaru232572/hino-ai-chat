CREATE TABLE IF NOT EXISTS native_message_outputs(
  message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  parts_json TEXT NOT NULL,
  metadata_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS native_message_assets(
  id TEXT PRIMARY KEY,
  message_id TEXT NOT NULL REFERENCES native_message_outputs(message_id) ON DELETE CASCADE,
  media_type TEXT NOT NULL,
  bytes BLOB NOT NULL
);

CREATE INDEX IF NOT EXISTS native_assets_by_message ON native_message_assets(message_id);

-- Only revise projected history for durable old content. In-place retry
-- explicitly advances the revision as part of its own transition to streaming.
CREATE TRIGGER IF NOT EXISTS revise_sdk_history_on_message_edit
AFTER UPDATE OF content,status ON messages
WHEN OLD.status IN ('complete','stopped') AND NEW.status<>'streaming'
 AND (OLD.content IS NOT NEW.content OR OLD.status IS NOT NEW.status)
BEGIN
  INSERT INTO conversation_history_revisions(conversation_id,revision) VALUES(OLD.conversation_id,1)
  ON CONFLICT(conversation_id) DO UPDATE SET revision=revision+1;
END;

CREATE TRIGGER IF NOT EXISTS revise_sdk_history_on_message_removal
AFTER DELETE ON messages
WHEN OLD.status IN ('complete','stopped')
BEGIN
  INSERT INTO conversation_history_revisions(conversation_id,revision)
  SELECT id,1 FROM conversations WHERE id=OLD.conversation_id
  ON CONFLICT(conversation_id) DO UPDATE SET revision=revision+1;
END;

CREATE TRIGGER IF NOT EXISTS revise_sdk_history_on_privacy_insert
AFTER INSERT ON message_ai_state
WHEN NEW.ai_allowed=0 OR NEW.privacy_cancelled=1
BEGIN
  INSERT INTO conversation_history_revisions(conversation_id,revision)
  SELECT m.conversation_id,1 FROM messages m WHERE m.id=NEW.message_id AND m.status IN ('complete','stopped')
   AND EXISTS(SELECT 1 FROM messages a WHERE a.conversation_id=m.conversation_id AND a.turn_id=m.turn_id
               AND a.role='assistant' AND a.status IN ('complete','stopped'))
  ON CONFLICT(conversation_id) DO UPDATE SET revision=revision+1;
END;

CREATE TRIGGER IF NOT EXISTS revise_sdk_history_on_privacy_update
AFTER UPDATE OF ai_allowed,privacy_cancelled ON message_ai_state
WHEN (OLD.ai_allowed=1 AND NEW.ai_allowed=0) OR (OLD.privacy_cancelled=0 AND NEW.privacy_cancelled=1)
BEGIN
  INSERT INTO conversation_history_revisions(conversation_id,revision)
  SELECT m.conversation_id,1 FROM messages m WHERE m.id=NEW.message_id AND m.status IN ('complete','stopped')
   AND EXISTS(SELECT 1 FROM messages a WHERE a.conversation_id=m.conversation_id AND a.turn_id=m.turn_id
               AND a.role='assistant' AND a.status IN ('complete','stopped'))
  ON CONFLICT(conversation_id) DO UPDATE SET revision=revision+1;
END;
