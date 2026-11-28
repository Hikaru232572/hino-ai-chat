-- Existing switches and history cursors are not destination-bound permissions.
ALTER TABLE memory_settings ADD COLUMN backfill_enabled INTEGER NOT NULL DEFAULT 0
 CHECK(backfill_enabled IN (0,1));
CREATE TABLE memory_remote_grants(
 id TEXT PRIMARY KEY,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 purpose TEXT NOT NULL CHECK(purpose IN ('live','backfill','chat_context')),
 scope_key TEXT NOT NULL DEFAULT '',
 model_entry_id TEXT NOT NULL,
 route_digest TEXT NOT NULL CHECK(length(route_digest)=64),
 recipient TEXT NOT NULL,
 live_after_seq INTEGER,
 approved_at INTEGER NOT NULL,
 expires_at INTEGER NOT NULL CHECK(expires_at>approved_at),
 revoked_at INTEGER,
 CHECK((purpose='live' AND scope_key='' AND live_after_seq IS NOT NULL AND live_after_seq>=0)
    OR (purpose='backfill' AND scope_key<>'' AND live_after_seq IS NULL)
    OR (purpose='chat_context' AND scope_key<>'' AND live_after_seq IS NULL)),
 CHECK(revoked_at IS NULL OR revoked_at>=approved_at)
);
CREATE UNIQUE INDEX one_active_memory_remote_grant
 ON memory_remote_grants(bot_id,purpose,scope_key) WHERE revoked_at IS NULL;

CREATE TABLE memory_remote_audit_key(
 id INTEGER PRIMARY KEY CHECK(id=1),
 protected_key BLOB NOT NULL
);
CREATE TABLE memory_remote_deliveries(
 id TEXT PRIMARY KEY,
 bot_id TEXT NOT NULL,
 grant_id TEXT NOT NULL,
 purpose TEXT NOT NULL,
 recipient TEXT NOT NULL,
 job_or_turn_id TEXT NOT NULL,
 attempt_number INTEGER NOT NULL CHECK(attempt_number>0),
 approved_at INTEGER NOT NULL,
 started_at INTEGER NOT NULL,
 transport TEXT NOT NULL,
 payload_bytes INTEGER NOT NULL CHECK(payload_bytes>0),
 payload_mac TEXT NOT NULL CHECK(length(payload_mac)=64),
 source_count INTEGER NOT NULL CHECK(source_count>=0),
 outcome TEXT NOT NULL,
 provider_ack_mac TEXT
);
CREATE INDEX memory_remote_delivery_attempts ON memory_remote_deliveries(bot_id,job_or_turn_id,transport);
CREATE TABLE memory_remote_delivery_sources(
 delivery_id TEXT NOT NULL REFERENCES memory_remote_deliveries(id) ON DELETE CASCADE,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 source_kind TEXT NOT NULL CHECK(source_kind IN ('message','memory')),
 source_ref TEXT NOT NULL,
 source_revision INTEGER NOT NULL CHECK(source_revision>0),
 byte_from INTEGER NOT NULL CHECK(byte_from>=0),
 byte_to INTEGER NOT NULL CHECK(byte_to>=byte_from),
 PRIMARY KEY(delivery_id,source_kind,source_ref,source_revision,byte_from,byte_to)
);
CREATE INDEX memory_remote_source_lookup ON memory_remote_delivery_sources(bot_id,source_kind,source_ref);
CREATE TRIGGER memory_remote_source_delete_message AFTER DELETE ON messages BEGIN
 DELETE FROM memory_remote_delivery_sources WHERE source_kind='message' AND source_ref=OLD.id;
END;
CREATE TRIGGER memory_remote_source_delete_memory AFTER DELETE ON memory_items BEGIN
 DELETE FROM memory_remote_delivery_sources WHERE source_kind='memory' AND source_ref=OLD.id AND bot_id=OLD.bot_id;
END;
INSERT INTO memory_fts(memory_fts,rank) VALUES('secure-delete',1);
INSERT INTO history_fts(history_fts,rank) VALUES('secure-delete',1);
CREATE TABLE memory_native_cleanup(
 id INTEGER PRIMARY KEY CHECK(id=1),
 stage TEXT NOT NULL CHECK(stage IN ('pending','queued','done'))
);
INSERT INTO memory_native_cleanup VALUES(1,'pending');
