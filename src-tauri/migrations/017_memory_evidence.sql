-- Legacy evidence keeps its existing qualification, without inventing a source version.
ALTER TABLE memory_sources ADD COLUMN source_revision INTEGER CHECK(source_revision > 0);
ALTER TABLE memory_sources ADD COLUMN source_digest TEXT CHECK(
 (source_revision IS NULL AND source_digest IS NULL)
 OR (source_revision IS NOT NULL AND source_digest IS NOT NULL AND length(source_digest)=64)
);

CREATE TABLE memory_support_groups (
 bot_id TEXT NOT NULL,
 memory_id TEXT NOT NULL,
 group_id TEXT NOT NULL CHECK(length(group_id)>0),
 required_count INTEGER NOT NULL CHECK(required_count>0),
 PRIMARY KEY(bot_id,memory_id,group_id),
 FOREIGN KEY(bot_id,memory_id) REFERENCES memory_items(bot_id,id) ON DELETE CASCADE
);
CREATE TABLE memory_support_members (
 bot_id TEXT NOT NULL,
 memory_id TEXT NOT NULL,
 group_id TEXT NOT NULL CHECK(length(group_id)>0),
 source_ref TEXT NOT NULL,
 PRIMARY KEY(bot_id,memory_id,group_id,source_ref),
 FOREIGN KEY(bot_id,memory_id,group_id)
   REFERENCES memory_support_groups(bot_id,memory_id,group_id) ON DELETE CASCADE,
 FOREIGN KEY(bot_id,memory_id,source_ref)
   REFERENCES memory_sources(bot_id,memory_id,source_ref) ON DELETE CASCADE
);
CREATE INDEX memory_support_by_source ON memory_support_members(bot_id,memory_id,source_ref);

INSERT INTO memory_support_groups(bot_id,memory_id,group_id,required_count)
 SELECT bot_id,memory_id,'full:'||source_ref,1 FROM memory_sources WHERE support_kind='full'
 UNION ALL
 -- A legacy full source qualifies by itself when usable, and blocks the
 -- partial fallback when withdrawn. Only all-partial support needs a cohort.
 SELECT partial.bot_id,partial.memory_id,'partial:legacy',count(*) FROM memory_sources partial
   WHERE partial.support_kind='partial' AND NOT EXISTS (
     SELECT 1 FROM memory_sources whole
     WHERE whole.bot_id=partial.bot_id AND whole.memory_id=partial.memory_id AND whole.support_kind='full'
   ) GROUP BY partial.bot_id,partial.memory_id;
INSERT INTO memory_support_members(bot_id,memory_id,group_id,source_ref)
 SELECT bot_id,memory_id,'full:'||source_ref,source_ref FROM memory_sources WHERE support_kind='full'
 UNION ALL
 SELECT s.bot_id,s.memory_id,g.group_id,s.source_ref FROM memory_sources s
   JOIN memory_support_groups g USING(bot_id,memory_id)
   WHERE s.support_kind='partial' AND g.group_id='partial:legacy';

CREATE TRIGGER memory_support_full_insert AFTER INSERT ON memory_sources
 WHEN NEW.support_kind='full'
 BEGIN
   INSERT INTO memory_support_groups(bot_id,memory_id,group_id,required_count)
     VALUES(NEW.bot_id,NEW.memory_id,'full:'||NEW.source_ref,1)
     ON CONFLICT(bot_id,memory_id,group_id) DO NOTHING;
   INSERT INTO memory_support_members(bot_id,memory_id,group_id,source_ref)
     VALUES(NEW.bot_id,NEW.memory_id,'full:'||NEW.source_ref,NEW.source_ref);
 END;

CREATE TRIGGER memory_support_group_prune AFTER DELETE ON memory_support_members
 WHEN NOT EXISTS (
   SELECT 1 FROM memory_support_members
   WHERE bot_id=OLD.bot_id AND memory_id=OLD.memory_id AND group_id=OLD.group_id
 )
 BEGIN
   DELETE FROM memory_support_groups
     WHERE bot_id=OLD.bot_id AND memory_id=OLD.memory_id AND group_id=OLD.group_id;
 END;
