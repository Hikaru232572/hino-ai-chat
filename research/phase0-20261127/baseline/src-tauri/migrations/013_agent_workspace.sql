-- Remember which execution directory each CLI session was launched in so custom
-- project directories can still be resumed and privacy cleanup can find their
-- transcripts.
ALTER TABLE agent_contexts ADD COLUMN workspace TEXT;
ALTER TABLE agent_sessions ADD COLUMN workspace TEXT;
