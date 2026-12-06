-- Legacy tasks lack a frozen recipient. Retain their audit trail and real
-- committed files, but never send a legacy remote task ID to a new gateway.
CREATE TABLE media_jobs_v30(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
  message_id TEXT,
  operation_id TEXT NOT NULL,
  plan_id TEXT NOT NULL,
  model_ref TEXT NOT NULL,
  recipient TEXT NOT NULL,
  payload_hash TEXT NOT NULL,
  authorization TEXT,
  approved_at_millis INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL CHECK(status IN
    ('prepared','submitting','accepted','queued','running','ready','downloading','committed',
     'failed','cancelled','submission_unknown','stopped_locally','cancelled_upstream','expired','revoked')),
  remote_task_id TEXT,
  asset_paths TEXT NOT NULL DEFAULT '[]',
  output_path TEXT,
  retry_count INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

INSERT INTO media_jobs_v30(id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,
                           recipient,payload_hash,status,remote_task_id,asset_paths,output_path,
                           retry_count,error,created_at,updated_at)
SELECT id,bot_id,conversation_id,message_id,operation_id,plan_id,model_ref,recipient,payload_hash,
       CASE
         WHEN status='submitting' THEN 'submission_unknown'
         WHEN status='prepared' THEN 'failed'
         WHEN status IN ('accepted','queued','running','downloading') OR output_path LIKE 'video-task:%'
           THEN 'stopped_locally'
         WHEN status='ready' AND output_path IS NOT NULL THEN 'committed'
         WHEN status='ready' THEN 'failed'
         ELSE status
       END,
       remote_task_id,asset_paths,
       CASE WHEN output_path LIKE 'video-task:%' THEN NULL ELSE output_path END,
       retry_count,
       CASE
         WHEN status='submitting' THEN '旧任务受理结果未知，未重复提交。'
         WHEN status='prepared' THEN '旧任务在提交前中断，未发出。'
         WHEN status IN ('accepted','queued','running','downloading') OR output_path LIKE 'video-task:%'
           THEN '旧任务缺少原接收方授权，已停止本地查询。'
         ELSE error
       END,
       created_at,updated_at
FROM media_jobs;

DROP TABLE media_jobs;
ALTER TABLE media_jobs_v30 RENAME TO media_jobs;
CREATE INDEX media_jobs_by_conversation ON media_jobs(conversation_id,status);
CREATE UNIQUE INDEX media_jobs_bound_plan ON media_jobs(plan_id) WHERE authorization IS NOT NULL;
CREATE INDEX media_jobs_recovery ON media_jobs(status) WHERE status IN
    ('prepared','submitting','accepted','queued','running','ready','downloading');

-- Earlier builds could save sessions without proving the covered history.
UPDATE agent_contexts SET pending_cleanup=1 WHERE session_id IN (SELECT session_id FROM agent_sessions);
DELETE FROM agent_sessions;
