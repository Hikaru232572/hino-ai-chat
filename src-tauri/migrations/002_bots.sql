CREATE TABLE bots(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 80),
  persona TEXT NOT NULL,
  avatar_png BLOB CHECK(avatar_png IS NULL OR (typeof(avatar_png)='blob' AND length(avatar_png)<=524288)),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  CHECK(id<>'hino' OR (name='Hino' AND persona='' AND avatar_png IS NULL))
);
INSERT INTO bots VALUES('hino','Hino','',NULL,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'));
ALTER TABLE conversations ADD COLUMN bot_id TEXT REFERENCES bots(id) ON DELETE CASCADE;
UPDATE conversations SET bot_id='hino';
CREATE INDEX conversations_by_bot ON conversations(bot_id,updated_at);
CREATE TRIGGER conversation_requires_bot BEFORE INSERT ON conversations WHEN NEW.bot_id IS NULL
BEGIN SELECT RAISE(ABORT,'conversation requires bot'); END;
CREATE TRIGGER conversation_keeps_bot BEFORE UPDATE OF bot_id ON conversations WHEN NEW.bot_id IS NULL OR NEW.bot_id<>OLD.bot_id
BEGIN SELECT RAISE(ABORT,'conversation ownership is immutable'); END;
CREATE TRIGGER protect_hino_delete BEFORE DELETE ON bots WHEN OLD.id='hino'
BEGIN SELECT RAISE(ABORT,'Hino cannot be deleted'); END;
CREATE TRIGGER protect_hino_identity BEFORE UPDATE OF id ON bots WHEN OLD.id='hino'
BEGIN SELECT RAISE(ABORT,'Hino identity is immutable'); END;
INSERT OR IGNORE INTO settings(key,value) VALUES('last_bot','hino');
INSERT OR IGNORE INTO settings(key,value)
 SELECT 'last_conversation:hino',value FROM settings
 WHERE key='last_conversation' AND EXISTS(SELECT 1 FROM conversations WHERE id=value);
