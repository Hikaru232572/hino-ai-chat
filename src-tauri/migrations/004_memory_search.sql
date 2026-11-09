-- Rebuildable memory-only FTS. No raw-chat indexing or scheduler.
CREATE VIRTUAL TABLE memory_fts USING fts5(scope, tokens, content='', contentless_delete=1);
ALTER TABLE search_index_state ADD COLUMN coverage_revision INTEGER NOT NULL DEFAULT 0 CHECK(coverage_revision>=0);
CREATE TRIGGER memory_index_document_delete AFTER DELETE ON search_documents
 WHEN OLD.kind='memory' BEGIN
 DELETE FROM memory_fts WHERE rowid=OLD.doc_rowid;
END;
CREATE TRIGGER memory_index_insert AFTER INSERT ON memory_items BEGIN
 INSERT INTO search_documents(bot_id,kind,source_id,source_revision,char_length,generation,dirty)
 VALUES(NEW.bot_id,'memory',NEW.id,NEW.revision,length(NEW.content),1,1);
END;
CREATE TRIGGER memory_index_update AFTER UPDATE ON memory_items BEGIN
 DELETE FROM search_documents WHERE kind='memory' AND bot_id=NEW.bot_id AND source_id=NEW.id;
 INSERT INTO search_documents(bot_id,kind,source_id,source_revision,char_length,generation,dirty)
 SELECT NEW.bot_id,'memory',NEW.id,NEW.revision,length(NEW.content),1,1
 WHERE NEW.status IN ('active','superseded','pending') AND length(NEW.content)>0;
END;
CREATE TRIGGER memory_index_delete AFTER DELETE ON memory_items BEGIN
 DELETE FROM search_documents WHERE kind='memory' AND bot_id=OLD.bot_id AND source_id=OLD.id;
END;
-- Metadata only; bounded token backfill happens separately, and survives restart.
INSERT INTO search_documents(bot_id,kind,source_id,source_revision,char_length,generation,dirty)
 SELECT bot_id,'memory',id,revision,length(content),1,1 FROM memory_items
 WHERE status IN ('active','superseded','pending') AND length(content)>0
 ON CONFLICT(bot_id,kind,source_id,chunk_index,generation) DO UPDATE SET dirty=1;
