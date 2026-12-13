CREATE TABLE IF NOT EXISTS mcp_servers (
  id TEXT PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  transport TEXT NOT NULL CHECK(transport IN ('stdio', 'http')),
  enabled INTEGER NOT NULL DEFAULT 1,
  command TEXT NOT NULL DEFAULT '',
  args_json TEXT NOT NULL DEFAULT '[]',
  cwd TEXT NOT NULL DEFAULT '',
  url TEXT NOT NULL DEFAULT '',
  secrets_blob BLOB NOT NULL DEFAULT x'',
  tool_policies_json TEXT NOT NULL DEFAULT '{}',
  cached_tools_json TEXT NOT NULL DEFAULT '[]',
  last_status TEXT NOT NULL DEFAULT 'untested' CHECK(last_status IN ('untested', 'ok', 'error')),
  last_error TEXT,
  last_tested_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
-- SQLite uses rowid as the tie-breaker in ordinary indexes.
CREATE INDEX IF NOT EXISTS idx_mcp_servers_order ON mcp_servers(created_at);
