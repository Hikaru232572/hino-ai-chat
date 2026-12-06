-- Stage 5: SDK continuation must be invalidated when the conversation history
-- that the SDK session covers changes (native-model turns, in-place retries,
-- edits or withdrawals). Older sessions carry the revision they covered; a
-- mismatch forces resume:false so the turn rebuilds context from the local
-- history records instead of replaying supplier-private state.
--
-- The per-conversation revision starts at 0. Sessions from before this
-- migration have an unknown revision and rebuild once from local history.
ALTER TABLE agent_sessions ADD COLUMN history_revision INTEGER NOT NULL DEFAULT -1;
CREATE TABLE IF NOT EXISTS conversation_history_revisions(
  conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL
);
