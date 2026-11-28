-- Stage 2 embedded SDK sessions live in an isolated Claude config root. Remember
-- the root per owned transcript and the endpoint/model fingerprint per binding
-- so a different model/endpoint rebuilds instead of resuming the old session.
ALTER TABLE agent_contexts ADD COLUMN config_root TEXT;
ALTER TABLE agent_sessions ADD COLUMN config_fingerprint TEXT;
-- Bindings created by the previous print runtime can only be resumed from the
-- user's global ~/.claude, which stage 2 must not touch. Drop the bindings only.
DELETE FROM agent_sessions;
-- Old ownership rows point at the global root. Stage 2 cannot clean the global
-- config root, so abandon those rows instead of guessing a deletion target.
DELETE FROM agent_contexts;
