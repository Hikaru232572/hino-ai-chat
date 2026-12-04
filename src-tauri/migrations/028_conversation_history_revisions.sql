-- Stage 5: SDK continuation must be invalidated when the conversation history
-- that the SDK session covers changes (native-model turns, in-place retries,
-- edits or withdrawals). Older sessions carry the revision they covered; a
-- mismatch forces resume:false so the turn rebuilds context from the local
-- history records instead of replaying supplier-private state.
--
-- The per-conversation revision starts at 0 (every existing conversation is
-- versioned from the moment this migration runs; the first SDK save records
-- the revision it actually covered).
ALTER TABLE agent_sessions ADD COLUMN history_revision INTEGER NOT NULL DEFAULT 0;
CREATE TABLE IF NOT EXISTS conversation_history_revisions(
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL
);