-- Stage 1A: canonical data and safety metadata only. No FTS or background executor.
CREATE TABLE bot_memory_state(
 bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
 privacy_epoch INTEGER NOT NULL DEFAULT 0 CHECK(privacy_epoch>=0),
 data_revision INTEGER NOT NULL DEFAULT 0 CHECK(data_revision>=0),
 auto_from_seq INTEGER CHECK(auto_from_seq IS NULL OR auto_from_seq>=0),
 paused_reason TEXT
);
INSERT INTO bot_memory_state(bot_id) SELECT id FROM bots;
CREATE TRIGGER memory_bot_created AFTER INSERT ON bots BEGIN
 INSERT INTO bot_memory_state(bot_id) VALUES(NEW.id);
END;
CREATE TABLE memory_items(
 row_id INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE CHECK(length(id)>0),
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('fact','episode')),
 content TEXT NOT NULL,
 status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','superseded','pending','invalid','forgotten')),
 epistemic TEXT NOT NULL CHECK(epistemic IN ('asserted','plan','uncertain','hypothetical','roleplay')),
 topic_key TEXT, content_fingerprint TEXT NOT NULL,
 occurred_start TEXT, occurred_end TEXT, time_precision TEXT NOT NULL DEFAULT 'unknown',
 time_zone TEXT, valid_from TEXT, valid_to TEXT,
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>0),
 created_revision INTEGER NOT NULL CHECK(created_revision>0),
 origin TEXT NOT NULL CHECK(origin IN ('automatic','manual','confirmed')),
 manual_lock INTEGER NOT NULL DEFAULT 0 CHECK(manual_lock IN (0,1)),
 supersedes_id TEXT, algorithm_version TEXT NOT NULL,
 UNIQUE(bot_id,id), CHECK(status<>'active' OR length(trim(content))>0),
 CHECK(occurred_start IS NULL OR julianday(occurred_start) IS NOT NULL),
 CHECK(occurred_end IS NULL OR julianday(occurred_end) IS NOT NULL),
 CHECK(valid_from IS NULL OR julianday(valid_from) IS NOT NULL),
 CHECK(valid_to IS NULL OR julianday(valid_to) IS NOT NULL),
 CHECK(occurred_end IS NULL OR occurred_start IS NULL OR julianday(occurred_end)>=julianday(occurred_start)),
 CHECK(valid_to IS NULL OR valid_from IS NULL OR julianday(valid_to)>=julianday(valid_from)),
 CHECK(supersedes_id IS NULL OR supersedes_id<>id)
);
CREATE INDEX memory_by_bot ON memory_items(bot_id,status,row_id);
CREATE INDEX memory_by_topic ON memory_items(bot_id,topic_key);
CREATE TABLE memory_sources(
 id INTEGER PRIMARY KEY, bot_id TEXT NOT NULL,
 memory_id TEXT NOT NULL, source_kind TEXT NOT NULL CHECK(source_kind IN ('message','manual','retained')),
 source_ref TEXT NOT NULL CHECK(length(source_ref)>0),
 live_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
 conversation_ref TEXT, source_time TEXT NOT NULL,
 support_kind TEXT NOT NULL CHECK(support_kind IN ('full','partial','context')),
 state TEXT NOT NULL DEFAULT 'live' CHECK(state IN ('live','retained','blocked')),
 FOREIGN KEY(bot_id,memory_id) REFERENCES memory_items(bot_id,id) ON DELETE CASCADE,
 UNIQUE(bot_id,memory_id,source_ref),
 CHECK((source_kind='message' AND live_message_id=source_ref AND live_message_id IS NOT NULL)
    OR (source_kind IN ('manual','retained') AND live_message_id IS NULL))
);
CREATE INDEX source_by_reference ON memory_sources(bot_id,source_ref);
CREATE TABLE message_ai_state(
 message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 origin TEXT NOT NULL DEFAULT 'chat' CHECK(origin IN ('chat','local_control')),
 ai_allowed INTEGER NOT NULL DEFAULT 1 CHECK(ai_allowed IN (0,1)),
 evidence_allowed INTEGER NOT NULL DEFAULT 1 CHECK(evidence_allowed IN (0,1)),
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>0),
 privacy_cancelled INTEGER NOT NULL DEFAULT 0 CHECK(privacy_cancelled IN (0,1)),
 CHECK(origin<>'local_control' OR (ai_allowed=0 AND evidence_allowed=0))
);
CREATE TABLE message_context_links(
 id INTEGER PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 assistant_message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('memory','message','recent_range')),
 source_ref TEXT, source_version INTEGER CHECK(source_version IS NULL OR source_version>0),
 conversation_ref TEXT, from_seq INTEGER, to_seq INTEGER,
 CHECK((kind='recent_range' AND conversation_ref IS NOT NULL AND from_seq>0 AND to_seq>=from_seq)
    OR (kind IN ('memory','message') AND source_ref IS NOT NULL AND source_version>0))
);
CREATE INDEX context_by_source ON message_context_links(bot_id,kind,source_ref);
CREATE INDEX context_by_range ON message_context_links(bot_id,conversation_ref,from_seq,to_seq);
CREATE TABLE memory_rules(
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 operation_id TEXT NOT NULL, signature TEXT NOT NULL,
 operation_revision INTEGER NOT NULL DEFAULT 1 CHECK(operation_revision>0),
 failure_code TEXT,
 confirmation_json TEXT CHECK(confirmation_json IS NULL OR json_valid(confirmation_json)),
 kind TEXT NOT NULL CHECK(kind IN ('add','correct','delete','remove_source','forget')),
 status TEXT NOT NULL CHECK(status IN ('locating','awaiting_confirmation','blocked_until_resolution','applying','applied','cancelled','failed')),
 targets_json TEXT NOT NULL CHECK(json_valid(targets_json)),
 selected_json TEXT CHECK(selected_json IS NULL OR json_valid(selected_json)),
 fingerprints_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(fingerprints_json)),
 scope_unknown INTEGER NOT NULL DEFAULT 0 CHECK(scope_unknown IN (0,1)),
 created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
 result_json TEXT CHECK(result_json IS NULL OR json_valid(result_json)),
 PRIMARY KEY(bot_id,operation_id)
);
CREATE INDEX rules_by_status ON memory_rules(bot_id,status);
CREATE TABLE memory_jobs(
 job_id TEXT PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 lane TEXT NOT NULL CHECK(lane IN ('live','backfill','explicit')),
 from_seq INTEGER NOT NULL CHECK(from_seq>=0), to_seq INTEGER NOT NULL CHECK(to_seq>=from_seq),
 source_manifest TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(source_manifest)),
 privacy_epoch INTEGER NOT NULL DEFAULT 0 CHECK(privacy_epoch>=0),
 protocol_version INTEGER NOT NULL DEFAULT 1 CHECK(protocol_version>0),
 algorithm_version TEXT NOT NULL, config_fingerprint TEXT NOT NULL,
 model_entry_id TEXT REFERENCES models(id) ON DELETE SET NULL,
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','running','retry_wait','paused','succeeded','invalidated')),
 lease_owner TEXT, lease_until TEXT, retry_count INTEGER NOT NULL DEFAULT 0 CHECK(retry_count>=0),
 result_json TEXT CHECK(result_json IS NULL OR json_valid(result_json)),
 UNIQUE(bot_id,job_id)
);
CREATE INDEX jobs_by_bot ON memory_jobs(bot_id,status);
CREATE TABLE memory_progress(
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 lane TEXT NOT NULL CHECK(lane IN ('live','backfill')),
 consumed_seq INTEGER NOT NULL DEFAULT 0 CHECK(consumed_seq>=0),
 PRIMARY KEY(bot_id,conversation_id,lane)
);
CREATE TABLE memory_attempts(
 attempt_id TEXT PRIMARY KEY, bot_id TEXT NOT NULL, job_id TEXT NOT NULL,
 budget_day TEXT NOT NULL, reserved_input INTEGER NOT NULL CHECK(reserved_input>=0),
 reserved_output INTEGER NOT NULL CHECK(reserved_output>=0),
 used_input INTEGER CHECK(used_input IS NULL OR used_input>=0),
 used_output INTEGER CHECK(used_output IS NULL OR used_output>=0),
 counting_mode TEXT NOT NULL, outcome TEXT NOT NULL,
 FOREIGN KEY(bot_id,job_id) REFERENCES memory_jobs(bot_id,job_id) ON DELETE CASCADE
);
CREATE TABLE model_profiles(
 model_entry_id TEXT PRIMARY KEY REFERENCES models(id) ON DELETE CASCADE,
 window_tokens INTEGER CHECK(window_tokens IS NULL OR window_tokens>0),
 input_limit INTEGER CHECK(input_limit IS NULL OR input_limit>0),
 output_limit INTEGER CHECK(output_limit IS NULL OR output_limit>0),
 counting_mode TEXT NOT NULL DEFAULT 'conservative',
 output_parameter TEXT, structured_output TEXT,
 config_revision INTEGER NOT NULL DEFAULT 1 CHECK(config_revision>0)
);
CREATE TABLE search_documents(
 doc_rowid INTEGER PRIMARY KEY AUTOINCREMENT, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('memory','message')),
 source_id TEXT NOT NULL, source_revision INTEGER NOT NULL CHECK(source_revision>0),
 chunk_index INTEGER NOT NULL DEFAULT 0 CHECK(chunk_index>=0),
 char_offset INTEGER NOT NULL DEFAULT 0 CHECK(char_offset>=0),
 char_length INTEGER NOT NULL CHECK(char_length>=0),
 generation INTEGER NOT NULL CHECK(generation>0),
 dirty INTEGER NOT NULL DEFAULT 1 CHECK(dirty IN (0,1)),
 UNIQUE(bot_id,kind,source_id,chunk_index,generation)
);
CREATE INDEX search_by_source ON search_documents(bot_id,kind,source_id);
CREATE TABLE search_index_state(
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('memory','message')),
 algorithm_version TEXT NOT NULL, active_generation INTEGER, building_generation INTEGER,
 scan_high_water INTEGER NOT NULL DEFAULT 0 CHECK(scan_high_water>=0),
 scan_cursor INTEGER NOT NULL DEFAULT 0 CHECK(scan_cursor>=0),
 dirty_count INTEGER NOT NULL DEFAULT 0 CHECK(dirty_count>=0),
 status TEXT NOT NULL DEFAULT 'stale' CHECK(status IN ('stale','building','ready','failed')),
 PRIMARY KEY(bot_id,kind)
);
CREATE TRIGGER preserve_deleted_message_source BEFORE DELETE ON messages BEGIN
 UPDATE memory_sources SET source_kind='retained',state=CASE WHEN state='blocked' THEN 'blocked' ELSE 'retained' END,live_message_id=NULL WHERE live_message_id=OLD.id;
 DELETE FROM search_documents WHERE kind='message' AND source_id=OLD.id;
END;
CREATE TRIGGER memory_source_identity BEFORE UPDATE ON memory_sources
 WHEN NEW.bot_id<>OLD.bot_id OR NEW.memory_id<>OLD.memory_id OR NEW.source_ref<>OLD.source_ref
 BEGIN SELECT RAISE(ABORT,'immutable memory source'); END;
CREATE TRIGGER memory_identity BEFORE UPDATE ON memory_items
 WHEN NEW.bot_id<>OLD.bot_id OR NEW.id<>OLD.id OR NEW.row_id<>OLD.row_id OR NEW.revision<OLD.revision
  OR (NEW.content<>OLD.content AND NEW.revision<=OLD.revision)
 BEGIN SELECT RAISE(ABORT,'immutable memory identity or stale revision'); END;
CREATE TRIGGER memory_source_owner_insert BEFORE INSERT ON memory_sources
 WHEN NEW.live_message_id IS NOT NULL AND NOT EXISTS(
  SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id
  WHERE m.id=NEW.live_message_id AND c.bot_id=NEW.bot_id AND c.id=NEW.conversation_ref)
 BEGIN SELECT RAISE(ABORT,'memory source bot mismatch'); END;
CREATE TRIGGER memory_source_owner_update BEFORE UPDATE ON memory_sources
 WHEN NEW.live_message_id IS NOT NULL AND NOT EXISTS(
  SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id
  WHERE m.id=NEW.live_message_id AND c.bot_id=NEW.bot_id AND c.id=NEW.conversation_ref)
 BEGIN SELECT RAISE(ABORT,'memory source bot mismatch'); END;
CREATE TRIGGER memory_supersedes_owner BEFORE INSERT ON memory_items
 WHEN NEW.supersedes_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.supersedes_id AND bot_id=NEW.bot_id)
 BEGIN SELECT RAISE(ABORT,'supersedes bot mismatch'); END;
CREATE TRIGGER memory_supersedes_owner_update BEFORE UPDATE ON memory_items
 WHEN NEW.supersedes_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.supersedes_id AND bot_id=NEW.bot_id)
 BEGIN SELECT RAISE(ABORT,'supersedes bot mismatch'); END;
CREATE TRIGGER message_ai_state_owner_insert BEFORE INSERT ON message_ai_state WHEN NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.message_id AND c.bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER message_ai_state_owner_update BEFORE UPDATE ON message_ai_state WHEN NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.message_id AND c.bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER message_context_links_owner_insert BEFORE INSERT ON message_context_links WHEN NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.assistant_message_id AND m.role='assistant' AND c.bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER message_context_links_owner_update BEFORE UPDATE ON message_context_links WHEN NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.assistant_message_id AND m.role='assistant' AND c.bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER memory_jobs_owner_insert BEFORE INSERT ON memory_jobs WHEN NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_id AND bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER memory_jobs_owner_update BEFORE UPDATE ON memory_jobs WHEN NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_id AND bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER memory_progress_owner_insert BEFORE INSERT ON memory_progress WHEN NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_id AND bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER memory_progress_owner_update BEFORE UPDATE ON memory_progress WHEN NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_id AND bot_id=NEW.bot_id) BEGIN SELECT RAISE(ABORT,'bot ownership mismatch'); END;
CREATE TRIGGER memory_jobs_keeps_bot BEFORE UPDATE OF bot_id ON memory_jobs WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER memory_progress_keeps_bot BEFORE UPDATE OF bot_id ON memory_progress WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER message_ai_state_keeps_bot BEFORE UPDATE OF bot_id ON message_ai_state WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER message_context_links_keeps_bot BEFORE UPDATE OF bot_id ON message_context_links WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER memory_rules_keeps_bot BEFORE UPDATE OF bot_id ON memory_rules WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER search_documents_keeps_bot BEFORE UPDATE OF bot_id ON search_documents WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER search_index_state_keeps_bot BEFORE UPDATE OF bot_id ON search_index_state WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER bot_memory_state_keeps_bot BEFORE UPDATE OF bot_id ON bot_memory_state WHEN NEW.bot_id<>OLD.bot_id BEGIN SELECT RAISE(ABORT,'immutable bot ownership'); END;
CREATE TRIGGER context_source_insert BEFORE INSERT ON message_context_links
 WHEN (NEW.kind='memory' AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.source_ref AND bot_id=NEW.bot_id))
 OR (NEW.kind='message' AND NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.source_ref AND c.bot_id=NEW.bot_id))
 OR (NEW.kind='recent_range' AND NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_ref AND bot_id=NEW.bot_id))
 BEGIN SELECT RAISE(ABORT,'context source bot mismatch'); END;
CREATE TRIGGER search_source_insert BEFORE INSERT ON search_documents
 WHEN (NEW.kind='memory' AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.source_id AND bot_id=NEW.bot_id))
 OR (NEW.kind='message' AND NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.source_id AND c.bot_id=NEW.bot_id))
 BEGIN SELECT RAISE(ABORT,'index source bot mismatch'); END;
CREATE TRIGGER context_source_update BEFORE UPDATE ON message_context_links
 WHEN (NEW.kind='memory' AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.source_ref AND bot_id=NEW.bot_id))
 OR (NEW.kind='message' AND NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.source_ref AND c.bot_id=NEW.bot_id))
 OR (NEW.kind='recent_range' AND NOT EXISTS(SELECT 1 FROM conversations WHERE id=NEW.conversation_ref AND bot_id=NEW.bot_id))
 BEGIN SELECT RAISE(ABORT,'context source bot mismatch'); END;
CREATE TRIGGER search_source_update BEFORE UPDATE ON search_documents
 WHEN (NEW.kind='memory' AND NOT EXISTS(SELECT 1 FROM memory_items WHERE id=NEW.source_id AND bot_id=NEW.bot_id))
 OR (NEW.kind='message' AND NOT EXISTS(SELECT 1 FROM messages m JOIN conversations c ON c.id=m.conversation_id WHERE m.id=NEW.source_id AND c.bot_id=NEW.bot_id))
 BEGIN SELECT RAISE(ABORT,'index source bot mismatch'); END;
