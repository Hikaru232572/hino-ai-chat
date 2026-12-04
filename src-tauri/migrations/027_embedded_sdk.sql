-- Older continuations do not record which entry point created them.
-- Rebuild from application chat records and queue the derived contexts for cleanup.
UPDATE agent_contexts SET pending_cleanup=1;
DELETE FROM agent_sessions;
DELETE FROM settings WHERE key='agent_runtime';
