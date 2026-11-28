-- Local, rebuildable raw history index. No body copies, cloud jobs or vectors.
CREATE VIRTUAL TABLE history_fts USING fts5(scope,tokens,content='',contentless_delete=1);
CREATE TABLE history_work(
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 generation INTEGER NOT NULL CHECK(generation>0),
 source_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 next_offset INTEGER NOT NULL DEFAULT 0 CHECK(next_offset>=0),
 PRIMARY KEY(bot_id,generation,source_id)
);
-- Body-free provenance survives default deletion, so later cleanup can still
-- reach a retained memory formed from a cross-conversation assistant echo.
CREATE TABLE deleted_message_coordinates(
 message_id TEXT PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 conversation_ref TEXT NOT NULL, seq INTEGER NOT NULL
);
CREATE TABLE retained_context_links(
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 derived_ref TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('message','memory','recent_range')),
 source_ref TEXT, conversation_ref TEXT, from_seq INTEGER, to_seq INTEGER
);
CREATE INDEX retained_context_source ON retained_context_links(bot_id,kind,source_ref);
CREATE INDEX retained_context_derived ON retained_context_links(bot_id,derived_ref);
CREATE VIEW source_dependency_edges AS
 SELECT bot_id,assistant_message_id AS derived_ref,kind,source_ref,conversation_ref,from_seq,to_seq FROM message_context_links
 UNION ALL SELECT bot_id,derived_ref,kind,source_ref,conversation_ref,from_seq,to_seq FROM retained_context_links;
CREATE VIEW source_coordinates AS
 SELECT m.id AS message_id,c.bot_id,m.conversation_id AS conversation_ref,m.seq FROM messages m JOIN conversations c ON c.id=m.conversation_id
 UNION SELECT message_id,bot_id,conversation_ref,seq FROM deleted_message_coordinates;
CREATE TRIGGER retain_conversation_coordinates BEFORE DELETE ON conversations
 WHEN EXISTS(SELECT 1 FROM bots WHERE id=OLD.bot_id) BEGIN
 INSERT OR IGNORE INTO deleted_message_coordinates(message_id,bot_id,conversation_ref,seq)
 SELECT id,OLD.bot_id,OLD.id,seq FROM messages WHERE conversation_id=OLD.id;
END;
CREATE TRIGGER retain_deleted_dependencies BEFORE DELETE ON messages BEGIN
 INSERT OR IGNORE INTO deleted_message_coordinates(message_id,bot_id,conversation_ref,seq)
 SELECT OLD.id,c.bot_id,OLD.conversation_id,OLD.seq FROM conversations c JOIN bots b ON b.id=c.bot_id WHERE c.id=OLD.conversation_id;
 INSERT INTO retained_context_links(bot_id,derived_ref,kind,source_ref,conversation_ref,from_seq,to_seq)
 SELECT bot_id,assistant_message_id,kind,source_ref,conversation_ref,from_seq,to_seq FROM message_context_links WHERE assistant_message_id=OLD.id AND EXISTS(SELECT 1 FROM bots WHERE id=bot_id);
END;
CREATE VIEW history_eligible AS
 SELECT m.id,m.seq,c.bot_id,m.conversation_id,m.role,m.content,m.created_at,
 coalesce(s.revision,1) AS revision
 FROM messages m JOIN conversations c ON c.id=m.conversation_id
 LEFT JOIN message_ai_state s ON s.message_id=m.id
 WHERE m.status IN ('complete','stopped') AND length(m.content)>0
 AND coalesce(s.ai_allowed,1)=1 AND coalesce(s.evidence_allowed,1)=1
 AND coalesce(s.privacy_cancelled,0)=0 AND coalesce(s.origin,'chat')='chat';
CREATE TRIGGER history_document_delete AFTER DELETE ON search_documents WHEN OLD.kind='message' BEGIN
 DELETE FROM history_fts WHERE rowid=OLD.doc_rowid;
 UPDATE search_index_state SET status='stale',coverage_revision=coverage_revision+1 WHERE bot_id=OLD.bot_id AND kind='message';
END;
CREATE TRIGGER history_message_insert AFTER INSERT ON messages BEGIN
 INSERT OR IGNORE INTO history_work(bot_id,generation,source_id)
 SELECT c.bot_id,g.generation,NEW.id FROM conversations c JOIN (
 SELECT bot_id,active_generation AS generation FROM search_index_state WHERE kind='message'
 UNION SELECT bot_id,building_generation FROM search_index_state WHERE kind='message'
 ) g ON g.bot_id=c.bot_id WHERE c.id=NEW.conversation_id AND g.generation IS NOT NULL;
 UPDATE search_index_state SET coverage_revision=coverage_revision+1,status=CASE WHEN building_generation IS NULL THEN 'stale' ELSE 'building' END
 WHERE kind='message' AND bot_id=(SELECT bot_id FROM conversations WHERE id=NEW.conversation_id);
END;
-- A changed source version invalidates tokens in BOTH generations immediately.
CREATE TRIGGER history_message_update AFTER UPDATE OF content,status,created_at,role ON messages
 WHEN NEW.content<>OLD.content OR NEW.status<>OLD.status OR NEW.created_at<>OLD.created_at OR NEW.role<>OLD.role BEGIN
 INSERT INTO message_ai_state(message_id,bot_id,revision)
 SELECT NEW.id,bot_id,2 FROM conversations WHERE id=NEW.conversation_id
 ON CONFLICT(message_id) DO UPDATE SET revision=revision+1;
 UPDATE memory_sources SET state='blocked' WHERE live_message_id=NEW.id AND NEW.content<>OLD.content;
END;
CREATE TRIGGER history_state_insert AFTER INSERT ON message_ai_state BEGIN
 DELETE FROM search_documents WHERE kind='message' AND source_id=NEW.message_id;
 INSERT INTO history_work(bot_id,generation,source_id)
 SELECT bot_id,generation,NEW.message_id FROM (
 SELECT bot_id,active_generation AS generation FROM search_index_state WHERE kind='message'
 UNION SELECT bot_id,building_generation FROM search_index_state WHERE kind='message'
 ) WHERE bot_id=NEW.bot_id AND generation IS NOT NULL
 ON CONFLICT(bot_id,generation,source_id) DO UPDATE SET next_offset=0;
 UPDATE search_index_state SET coverage_revision=coverage_revision+1,status=CASE WHEN building_generation IS NULL THEN 'stale' ELSE 'building' END WHERE kind='message' AND bot_id=NEW.bot_id;
END;
CREATE TRIGGER history_state_update AFTER UPDATE ON message_ai_state BEGIN
 DELETE FROM search_documents WHERE kind='message' AND source_id=NEW.message_id;
 INSERT INTO history_work(bot_id,generation,source_id)
 SELECT bot_id,generation,NEW.message_id FROM (
 SELECT bot_id,active_generation AS generation FROM search_index_state WHERE kind='message'
 UNION SELECT bot_id,building_generation FROM search_index_state WHERE kind='message'
 ) WHERE bot_id=NEW.bot_id AND generation IS NOT NULL
 ON CONFLICT(bot_id,generation,source_id) DO UPDATE SET next_offset=0;
 UPDATE search_index_state SET coverage_revision=coverage_revision+1,status=CASE WHEN building_generation IS NULL THEN 'stale' ELSE 'building' END WHERE kind='message' AND bot_id=NEW.bot_id;
END;
CREATE TRIGGER history_state_delete AFTER DELETE ON message_ai_state BEGIN
 DELETE FROM search_documents WHERE kind='message' AND source_id=OLD.message_id;
 INSERT OR IGNORE INTO history_work(bot_id,generation,source_id)
 SELECT bot_id,generation,OLD.message_id FROM (
 SELECT bot_id,active_generation AS generation FROM search_index_state WHERE kind='message'
 UNION SELECT bot_id,building_generation FROM search_index_state WHERE kind='message'
 ) WHERE bot_id=OLD.bot_id AND generation IS NOT NULL AND EXISTS(SELECT 1 FROM messages WHERE id=OLD.message_id);
 UPDATE search_index_state SET coverage_revision=coverage_revision+1,status='stale' WHERE kind='message' AND bot_id=OLD.bot_id;
END;
CREATE TRIGGER history_message_delete BEFORE DELETE ON messages BEGIN
 DELETE FROM search_documents WHERE kind='message' AND source_id=OLD.id;
 DELETE FROM history_work WHERE source_id=OLD.id;
 UPDATE search_index_state SET coverage_revision=coverage_revision+1,status=CASE WHEN building_generation IS NULL THEN 'stale' ELSE 'building' END WHERE kind='message' AND bot_id=(SELECT bot_id FROM conversations WHERE id=OLD.conversation_id);
END;
CREATE TRIGGER history_work_owner BEFORE INSERT ON history_work WHEN NOT EXISTS(
 SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.source_id AND c.bot_id=NEW.bot_id
) BEGIN SELECT RAISE(ABORT,'history work bot mismatch'); END;
