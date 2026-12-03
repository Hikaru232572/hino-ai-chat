-- Record the exact sources used at delegation. Keep their identities if a
-- source is removed so that missing sources cannot grant access to a task.
CREATE TABLE codex_task_attachment_sources (
  task_id TEXT NOT NULL REFERENCES codex_attachment_origins(task_id) ON DELETE CASCADE,
  attachment_id TEXT NOT NULL,
  source_message_id TEXT NOT NULL,
  PRIMARY KEY(task_id, attachment_id)
);
