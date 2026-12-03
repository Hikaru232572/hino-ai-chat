CREATE TABLE codex_attachment_origins (
  task_id TEXT PRIMARY KEY REFERENCES codex_tasks(id) ON DELETE CASCADE,
  assistant_message_id TEXT NOT NULL,
  dependency_count INTEGER NOT NULL
);
