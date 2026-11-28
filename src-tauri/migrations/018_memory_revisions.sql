-- One observed system boundary for imported heads. Their earlier revisions
-- and the time at which they became known cannot be inferred from updated_at.
CREATE TABLE memory_authority_clock (
 id INTEGER PRIMARY KEY CHECK(id=1),
 last_us INTEGER NOT NULL CHECK(last_us>0)
);
INSERT INTO memory_authority_clock(id,last_us)
 VALUES(1, CAST(strftime('%s','now') AS INTEGER)*1000000
          + CAST(substr(strftime('%f','now'),4,3) AS INTEGER)*1000);

ALTER TABLE memory_items ADD COLUMN known_from_us INTEGER NOT NULL DEFAULT 0 CHECK(known_from_us>=0);
ALTER TABLE memory_items ADD COLUMN revision_reason TEXT NOT NULL DEFAULT 'legacy_snapshot'
 CHECK(revision_reason IN ('legacy_snapshot','created','confirmed','evidence_changed','state_change','supplement','corrected','revoked'));
UPDATE memory_items SET known_from_us=(SELECT last_us FROM memory_authority_clock WHERE id=1);

CREATE TRIGGER memory_import_observed_time AFTER INSERT ON memory_items WHEN NEW.known_from_us=0
 BEGIN
   UPDATE memory_authority_clock
     SET last_us=max(last_us+1,CAST(strftime('%s','now') AS INTEGER)*1000000
                              + CAST(substr(strftime('%f','now'),4,3) AS INTEGER)*1000)
     WHERE id=1;
   UPDATE memory_items SET known_from_us=(SELECT last_us FROM memory_authority_clock WHERE id=1)
     WHERE bot_id=NEW.bot_id AND id=NEW.id;
 END;

CREATE TABLE memory_item_history (
 bot_id TEXT NOT NULL,
 memory_id TEXT NOT NULL,
 revision INTEGER NOT NULL CHECK(revision>0),
 known_from_us INTEGER NOT NULL CHECK(known_from_us>0),
 known_until_us INTEGER NOT NULL CHECK(known_until_us>known_from_us),
 revision_reason TEXT NOT NULL,
 snapshot_json TEXT NOT NULL CHECK(json_valid(snapshot_json) AND json_type(snapshot_json)='object'),
 support_groups_json TEXT NOT NULL CHECK(json_valid(support_groups_json) AND json_type(support_groups_json)='array'),
 PRIMARY KEY(bot_id,memory_id,revision),
 FOREIGN KEY(bot_id,memory_id) REFERENCES memory_items(bot_id,id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX memory_history_boundary ON memory_item_history(bot_id,memory_id,known_from_us);
