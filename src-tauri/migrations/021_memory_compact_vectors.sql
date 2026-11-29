-- Keep the same BGE embedding space and compact its derived SQLite projection.
DROP TRIGGER memory_embedding_privacy;
DROP TRIGGER memory_embedding_projection;
DROP INDEX memory_embeddings_bot;
ALTER TABLE memory_embeddings RENAME TO memory_embeddings_v20;
CREATE TABLE memory_embeddings(
 doc_rowid INTEGER PRIMARY KEY REFERENCES search_documents(doc_rowid) ON DELETE CASCADE,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 space TEXT NOT NULL CHECK(space='bge-m3-int8-469da05-cls-512-q8-v2'),
 vector BLOB NOT NULL CHECK(length(vector)=1028)
);
CREATE INDEX memory_embeddings_bot ON memory_embeddings(bot_id,doc_rowid);
CREATE TRIGGER memory_embedding_privacy AFTER UPDATE OF privacy_epoch ON bot_memory_state
 WHEN OLD.privacy_epoch<>NEW.privacy_epoch BEGIN
 DELETE FROM memory_embeddings WHERE bot_id=NEW.bot_id;
END;
CREATE TRIGGER memory_embedding_projection AFTER UPDATE ON search_documents
 WHEN OLD.source_revision<>NEW.source_revision OR OLD.char_offset<>NEW.char_offset
 OR OLD.char_length<>NEW.char_length OR NEW.dirty<>0 BEGIN
 DELETE FROM memory_embeddings WHERE doc_rowid=NEW.doc_rowid;
END;
