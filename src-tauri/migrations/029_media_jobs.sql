-- Stage 6: Magpie media job persistence.
--
-- A media task is durable from the moment it is frozen: the row is inserted
-- BEFORE the first outbound request, so a crash can never silently re-submit
-- and double-charge. state transitions are owned by the host.
CREATE TABLE media_jobs(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message_id TEXT,
  operation_id TEXT NOT NULL,
  plan_id TEXT NOT NULL,
  model_ref TEXT NOT NULL,
  recipient TEXT NOT NULL,
  payload_hash TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN
    ('prepared','submitting','accepted','queued','running','ready','downloading','committed','failed','cancelled')),
  remote_task_id TEXT,
  asset_paths TEXT NOT NULL DEFAULT '[]',
  output_path TEXT,
  retry_count INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX media_jobs_by_conversation ON media_jobs(conversation_id,status);
CREATE INDEX media_jobs_recovery ON media_jobs(status) WHERE status IN ('prepared','submitting','accepted','queued','running','downloading');