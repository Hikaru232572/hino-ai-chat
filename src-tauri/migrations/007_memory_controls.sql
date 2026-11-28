-- Local commands are not chat evidence. Pending payloads survive restart.
CREATE TABLE memory_controls(
 operation_id TEXT NOT NULL,
 bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
 conversation_ref TEXT,
 signature TEXT NOT NULL,
 intent TEXT NOT NULL CHECK(intent IN ('remember','correct','forget','state_change')),
 body TEXT NOT NULL,
 status TEXT NOT NULL CHECK(status IN ('awaiting_confirmation','blocked_until_resolution','applied','cancelled','failed')),
 revision INTEGER NOT NULL DEFAULT 1,
 candidates_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(candidates_json)),
 receipt_json TEXT CHECK(receipt_json IS NULL OR json_valid(receipt_json)),
 decision_fingerprint TEXT,
 failure_code TEXT,
 created_at TEXT NOT NULL,
 PRIMARY KEY(bot_id,operation_id)
);
CREATE INDEX controls_by_bot ON memory_controls(bot_id,status);
-- A new explicit snapshot may be authorized without unblocking old evidence.
CREATE TABLE memory_restore_grants(
 bot_id TEXT NOT NULL,
 memory_id TEXT NOT NULL,
 operation_id TEXT NOT NULL,
 PRIMARY KEY(bot_id,memory_id),
 FOREIGN KEY(bot_id,memory_id) REFERENCES memory_items(bot_id,id) ON DELETE CASCADE,
 FOREIGN KEY(bot_id,operation_id) REFERENCES memory_controls(bot_id,operation_id) ON DELETE CASCADE
);
-- Keep the recovery entrance for stage 1A–4 pending privacy primitives.
INSERT INTO memory_controls(operation_id,bot_id,signature,intent,body,status,candidates_json,failure_code,created_at)
 SELECT operation_id,bot_id,signature,'forget','',
 CASE WHEN status='failed' THEN 'failed' WHEN scope_unknown=1 THEN 'blocked_until_resolution' ELSE 'awaiting_confirmation' END,
 (SELECT json_group_array(json_object('target',json(value),'proof','')) FROM json_each(targets_json)),failure_code,created_at
 FROM memory_rules WHERE status NOT IN ('applied','cancelled');
