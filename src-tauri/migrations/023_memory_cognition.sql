-- One local, body-free signal per user message. The original source remains authoritative.
CREATE TABLE memory_cognition_key (key BLOB NOT NULL CHECK(length(key)=32));
INSERT INTO memory_cognition_key VALUES(randomblob(32));

CREATE TABLE memory_cognition_signals (
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 facet_key TEXT NOT NULL CHECK(length(facet_key)=64),
 source_revision INTEGER NOT NULL CHECK(source_revision>0),
 source_digest TEXT NOT NULL CHECK(length(source_digest)=64),
 live_counter INTEGER NOT NULL DEFAULT 0 CHECK(live_counter IN (0,1)),
 PRIMARY KEY(bot_id,message_id)
);
CREATE INDEX memory_cognition_signals_by_facet ON memory_cognition_signals(bot_id,facet_key);
CREATE INDEX memory_cognition_live_counter ON memory_cognition_signals(bot_id,facet_key) WHERE live_counter=1;

CREATE TABLE memory_cognition_reviews (
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 facet_key TEXT NOT NULL CHECK(length(facet_key)=64),
 memory_id TEXT,
 status TEXT NOT NULL CHECK(status IN ('pending','available','needs_review','withdrawn')),
 reason TEXT NOT NULL CHECK(reason IN ('insufficient','independent_support','counter','state_change','restricted')),
 reviewed_at INTEGER NOT NULL,
 blocked_through INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(bot_id,facet_key),
 FOREIGN KEY(bot_id,memory_id) REFERENCES memory_items(bot_id,id) ON DELETE CASCADE
);

CREATE INDEX memory_cognition_items ON memory_items(bot_id,id)
 WHERE algorithm_version IN ('cognition-goal-v1','cognition-thinking-v1','cognition-value-v1');

-- Source edits and raw deletion invalidate any resumable Agent context
-- immediately. Retrieval also checks the original pinned support cohort.
CREATE TRIGGER memory_cognition_root_edit BEFORE UPDATE OF content,status,created_at,role ON messages
 WHEN (NEW.content<>OLD.content OR NEW.status<>OLD.status OR NEW.created_at<>OLD.created_at OR NEW.role<>OLD.role)
 BEGIN
   UPDATE bot_memory_state SET privacy_epoch=privacy_epoch+1
   WHERE bot_id=(SELECT bot_id FROM conversations WHERE id=OLD.conversation_id)
     AND EXISTS (SELECT 1 FROM memory_sources s JOIN memory_items m USING(bot_id)
       WHERE s.bot_id=bot_memory_state.bot_id AND s.memory_id=m.id AND s.live_message_id=OLD.id
         AND m.status IN ('active','superseded') AND m.manual_lock=0
         AND m.algorithm_version IN ('cognition-goal-v1','cognition-thinking-v1','cognition-value-v1'));
   UPDATE memory_jobs SET status='invalidated',error_code='cognition_changed',lease_owner=NULL,lease_until=NULL
     WHERE bot_id=(SELECT bot_id FROM conversations WHERE id=OLD.conversation_id)
       AND status IN ('pending','running','retry_wait')
       AND privacy_epoch<>(SELECT privacy_epoch FROM bot_memory_state b WHERE b.bot_id=memory_jobs.bot_id);
 END;
CREATE TRIGGER memory_cognition_root_delete BEFORE DELETE ON messages
 BEGIN
   UPDATE bot_memory_state SET privacy_epoch=privacy_epoch+1
   WHERE bot_id=(SELECT bot_id FROM conversations WHERE id=OLD.conversation_id)
     AND EXISTS (SELECT 1 FROM memory_sources s JOIN memory_items m USING(bot_id)
       WHERE s.bot_id=bot_memory_state.bot_id AND s.memory_id=m.id AND s.live_message_id=OLD.id
         AND m.status IN ('active','superseded') AND m.manual_lock=0
         AND m.algorithm_version IN ('cognition-goal-v1','cognition-thinking-v1','cognition-value-v1'));
   UPDATE memory_jobs SET status='invalidated',error_code='cognition_changed',lease_owner=NULL,lease_until=NULL
     WHERE bot_id=(SELECT bot_id FROM conversations WHERE id=OLD.conversation_id)
       AND status IN ('pending','running','retry_wait')
       AND privacy_epoch<>(SELECT privacy_epoch FROM bot_memory_state b WHERE b.bot_id=memory_jobs.bot_id);
 END;
