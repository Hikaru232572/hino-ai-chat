-- Stage 4; additive migration. No source bodies or keys in job/attempt metadata.
CREATE TABLE memory_settings(
 bot_id TEXT PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
 model_entry_id TEXT REFERENCES models(id) ON DELETE SET NULL,
 enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
 revision INTEGER NOT NULL DEFAULT 1
);
ALTER TABLE memory_jobs ADD COLUMN data_revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE memory_jobs ADD COLUMN error_code TEXT;
ALTER TABLE memory_jobs ADD COLUMN next_run INTEGER NOT NULL DEFAULT 0;
ALTER TABLE memory_jobs ADD COLUMN created_at TEXT NOT NULL DEFAULT '';
ALTER TABLE memory_jobs ADD COLUMN candidate_manifest TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(candidate_manifest));
ALTER TABLE memory_attempts ADD COLUMN http_status INTEGER;
-- Global local-day reservations deliberately survive Bot/provider/job deletion.
CREATE TABLE memory_daily_budget(
 budget_day TEXT PRIMARY KEY, attempts INTEGER NOT NULL DEFAULT 0,
 input_reserved INTEGER NOT NULL DEFAULT 0, output_reserved INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX one_unfinished_memory_range ON memory_jobs(bot_id,conversation_id,lane)
 WHERE status IN ('pending','running','retry_wait','paused');
CREATE UNIQUE INDEX one_running_memory_job ON memory_jobs((1)) WHERE status='running';
CREATE TABLE memory_backfill_consent(
 consent_id TEXT PRIMARY KEY, bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 from_seq INTEGER NOT NULL, to_seq INTEGER NOT NULL CHECK(to_seq>from_seq),
 consumed_seq INTEGER NOT NULL, created_at TEXT NOT NULL,
 CHECK(from_seq>=0 AND consumed_seq>=from_seq AND consumed_seq<=to_seq)
);
ALTER TABLE memory_jobs ADD COLUMN consent_id TEXT REFERENCES memory_backfill_consent(consent_id) ON DELETE CASCADE;
