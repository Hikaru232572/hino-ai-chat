-- Formation work retains immutable receipts and uses the original window for repairs.
ALTER TABLE memory_jobs ADD COLUMN work_key TEXT;
ALTER TABLE memory_jobs ADD COLUMN repair_of TEXT REFERENCES memory_jobs(job_id) ON DELETE CASCADE;
ALTER TABLE memory_jobs ADD COLUMN needs_rebuild INTEGER NOT NULL DEFAULT 0 CHECK(needs_rebuild IN (0,1));
ALTER TABLE memory_jobs ADD COLUMN batch_through INTEGER NOT NULL DEFAULT 0;

DROP INDEX one_unfinished_memory_range;
CREATE UNIQUE INDEX one_unfinished_memory_range ON memory_jobs(bot_id,conversation_id,lane)
 WHERE repair_of IS NULL AND status IN ('pending','running','retry_wait','paused');
CREATE UNIQUE INDEX one_unfinished_memory_repair ON memory_jobs(repair_of)
 WHERE repair_of IS NOT NULL AND status IN ('pending','running','retry_wait','paused');
CREATE UNIQUE INDEX memory_formation_work_key ON memory_jobs(work_key)
 WHERE work_key IS NOT NULL AND status<>'invalidated';
CREATE INDEX memory_formation_window ON memory_jobs(conversation_id,to_seq,from_seq) WHERE lane IN ('live','backfill');
CREATE INDEX memory_formation_dirty ON memory_jobs(bot_id,conversation_id,to_seq) WHERE needs_rebuild=1;

CREATE TABLE memory_formation_service (
 bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
 last_claim INTEGER NOT NULL CHECK(last_claim>0)
);
CREATE TABLE memory_organizer_backoff (
 route_digest TEXT PRIMARY KEY CHECK(length(route_digest)=64),
 next_run INTEGER NOT NULL
);

-- The existing history trigger advances the source revision and blocks edited
-- evidence. Keep receipts immutable and mark exactly the covered windows here.
CREATE TRIGGER memory_formation_source_edited AFTER UPDATE OF content,status,created_at,role ON messages
 WHEN OLD.status IN ('complete','stopped')
  AND (NEW.content<>OLD.content OR NEW.status<>OLD.status OR NEW.created_at<>OLD.created_at OR NEW.role<>OLD.role)
  AND coalesce((SELECT evidence_allowed FROM message_ai_state WHERE message_id=OLD.id),1)=1
 BEGIN
   UPDATE memory_jobs SET needs_rebuild=1
   WHERE conversation_id=OLD.conversation_id AND lane IN ('live','backfill')
     AND repair_of IS NULL AND status='succeeded' AND OLD.seq>from_seq AND OLD.seq<=to_seq
     AND EXISTS (SELECT 1 FROM json_each(source_manifest) WHERE json_extract(value,'$.id')=OLD.id);
   UPDATE memory_jobs SET status='invalidated',error_code='source_changed',lease_owner=NULL,lease_until=NULL
   WHERE conversation_id=OLD.conversation_id AND lane IN ('live','backfill')
     AND status IN ('pending','running','retry_wait','paused') AND OLD.seq>from_seq AND OLD.seq<=to_seq;
 END;
