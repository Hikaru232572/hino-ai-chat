CREATE TABLE attachments(
 id TEXT PRIMARY KEY,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 draft_id TEXT,
 source_message_id TEXT REFERENCES messages(id) ON DELETE CASCADE,
 name TEXT NOT NULL,
 media_type TEXT NOT NULL,
 byte_size INTEGER NOT NULL CHECK(byte_size>0),
 storage_key TEXT NOT NULL UNIQUE,
 created_at INTEGER NOT NULL,
 CHECK((draft_id IS NOT NULL) <> (source_message_id IS NOT NULL))
);
CREATE INDEX attachments_by_source ON attachments(source_message_id);
CREATE INDEX attachments_by_draft ON attachments(bot_id,draft_id);

CREATE TABLE message_attachments(
 message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 attachment_id TEXT NOT NULL REFERENCES attachments(id) ON DELETE CASCADE,
 position INTEGER NOT NULL CHECK(position>=0),
 PRIMARY KEY(message_id,attachment_id),
 UNIQUE(message_id,position)
);

-- The originating attachment/message IDs survive source removal for retained replies.
CREATE TABLE attachment_dependencies(
 message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 attachment_id TEXT NOT NULL,
 source_message_id TEXT NOT NULL,
 PRIMARY KEY(message_id,attachment_id)
);
CREATE INDEX attachment_dependencies_by_source ON attachment_dependencies(source_message_id);

CREATE TABLE attachment_native_sources(
 session_id TEXT NOT NULL,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 attachment_id TEXT NOT NULL,
 source_message_id TEXT NOT NULL,
 PRIMARY KEY(session_id,attachment_id)
);
CREATE INDEX attachment_native_sources_by_origin ON attachment_native_sources(source_message_id);

CREATE TABLE attachment_file_cleanup(storage_key TEXT PRIMARY KEY);
CREATE TRIGGER queue_attachment_file_cleanup AFTER DELETE ON attachments
BEGIN
 INSERT OR IGNORE INTO attachment_file_cleanup(storage_key) VALUES(OLD.storage_key);
END;

CREATE TRIGGER invalidate_attachment_native_before_source_delete BEFORE DELETE ON attachments
WHEN OLD.source_message_id IS NOT NULL
BEGIN
 UPDATE agent_contexts SET pending_cleanup=1
 WHERE session_id IN (SELECT session_id FROM attachment_native_sources WHERE attachment_id=OLD.id);
 DELETE FROM agent_sessions
 WHERE session_id IN (SELECT session_id FROM attachment_native_sources WHERE attachment_id=OLD.id);
END;

CREATE TRIGGER invalidate_attachment_native_after_source_revoke AFTER UPDATE OF ai_allowed,privacy_cancelled ON message_ai_state
WHEN (NEW.ai_allowed=0 AND OLD.ai_allowed=1) OR (NEW.privacy_cancelled=1 AND OLD.privacy_cancelled=0)
BEGIN
 UPDATE agent_contexts SET pending_cleanup=1
 WHERE session_id IN (SELECT session_id FROM attachment_native_sources WHERE source_message_id=NEW.message_id);
 DELETE FROM agent_sessions
 WHERE session_id IN (SELECT session_id FROM attachment_native_sources WHERE source_message_id=NEW.message_id);
END;
