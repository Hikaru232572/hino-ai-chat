use crate::{db::Db, secrets};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

const RESERVED: &[&str] = &["hino_memory", "hino_magpie_probe", "hino_browser"];
const MIN_REDACTION_LENGTH: usize = 8;
const ENV_CREDENTIAL_MARKERS: &[&str] = &[
    "KEY", "TOKEN", "SECRET", "PASS", "PWD", "AUTH", "CRED", "COOKIE", "SESSION", "PRIVATE",
    "CERT", "SIGN", "BEARER", "PAT", "DSN", "CONN", "URI", "URL",
];
const COLUMNS: &str = "id,slug,name,transport,enabled,command,args_json,cwd,url,secrets_blob,
    tool_policies_json,cached_tools_json,last_status,last_error,last_tested_at";

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Stdio,
    Http,
}

impl Transport {
    fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolPolicy {
    Allow,
    Ask,
    Deny,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct McpSecrets {
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub legacy_sse: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerEntry {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub transport: Transport,
    pub enabled: bool,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub url: String,
    pub tool_policies: BTreeMap<String, ToolPolicy>,
    pub cached_tools: Vec<McpToolInfo>,
    pub last_status: String,
    pub last_error: Option<String>,
    pub last_tested_at: Option<String>,
    pub env_keys: Vec<String>,
    pub header_keys: Vec<String>,
    pub legacy_sse: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerInput {
    pub id: Option<String>,
    pub slug: String,
    pub name: String,
    pub transport: Transport,
    pub enabled: bool,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub set_env: BTreeMap<String, String>,
    #[serde(default)]
    pub remove_env_keys: Vec<String>,
    #[serde(default)]
    pub set_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub remove_header_keys: Vec<String>,
    pub tool_policies: Option<BTreeMap<String, ToolPolicy>>,
    #[serde(skip)]
    pub(crate) legacy_sse: Option<bool>,
}

pub(crate) struct RuntimeMcpServer {
    pub entry: McpServerEntry,
    pub secrets: McpSecrets,
    encrypted: Vec<u8>,
}

fn db_error(error: rusqlite::Error) -> String {
    format!("MCP SQLite: {error}")
}

fn json_error(error: serde_json::Error) -> String {
    format!("MCP JSON: {error}")
}

fn decode<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<T> {
    let raw: String = row.get(index)?;
    serde_json::from_str(&raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn row_server(row: &rusqlite::Row<'_>) -> rusqlite::Result<(McpServerEntry, Vec<u8>)> {
    let transport: String = row.get(3)?;
    let transport = match transport.as_str() {
        "stdio" => Transport::Stdio,
        "http" => Transport::Http,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok((
        McpServerEntry {
            id: row.get(0)?,
            slug: row.get(1)?,
            name: row.get(2)?,
            transport,
            enabled: row.get(4)?,
            command: row.get(5)?,
            args: decode(row, 6)?,
            cwd: row.get(7)?,
            url: row.get(8)?,
            tool_policies: decode(row, 10)?,
            cached_tools: decode(row, 11)?,
            last_status: row.get(12)?,
            last_error: row.get(13)?,
            last_tested_at: row.get(14)?,
            env_keys: Vec::new(),
            header_keys: Vec::new(),
            legacy_sse: false,
        },
        row.get(9)?,
    ))
}

fn read_server(
    (mut entry, encrypted): (McpServerEntry, Vec<u8>),
) -> Result<RuntimeMcpServer, String> {
    let secrets: McpSecrets = if encrypted.is_empty() {
        McpSecrets::default()
    } else {
        serde_json::from_str(&secrets::unprotect(&encrypted)?).map_err(json_error)?
    };
    entry.env_keys = secrets.env.keys().cloned().collect();
    entry.header_keys = secrets.headers.keys().cloned().collect();
    entry.legacy_sse = secrets.legacy_sse;
    Ok(RuntimeMcpServer {
        entry,
        secrets,
        encrypted,
    })
}

fn server(connection: &Connection, id: &str) -> Result<RuntimeMcpServer, String> {
    connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM mcp_servers WHERE id=?"),
            [id],
            row_server,
        )
        .optional()
        .map_err(db_error)?
        .ok_or_else(|| format!("MCP server not found: {id}"))
        .and_then(read_server)
}

fn validate_tool_name(tool: &str) -> Result<(), String> {
    if tool.is_empty() || tool.chars().any(char::is_control) {
        return Err("Invalid MCP tool name.".into());
    }
    Ok(())
}

fn validate(input: &McpServerInput) -> Result<(), String> {
    if input.slug.is_empty()
        || input.slug.len() > 48
        || !input
            .slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
        || RESERVED.contains(&input.slug.as_str())
    {
        return Err("MCP slug must be 1–48 lowercase letters, digits, underscores or hyphens and cannot be reserved.".into());
    }
    if input.name.trim().is_empty()
        || input.name.chars().count() > 80
        || input.name.chars().any(char::is_control)
    {
        return Err("MCP name must be 1–80 characters without control characters.".into());
    }
    if let Some(policies) = &input.tool_policies {
        for tool in policies.keys() {
            validate_tool_name(tool)?;
        }
    }
    match input.transport {
        Transport::Stdio => {
            if input.command.trim().is_empty()
                || input.command.contains(['\0', '\r', '\n'])
                || input.args.iter().any(|arg| arg.contains('\0'))
            {
                return Err("Invalid MCP command or arguments.".into());
            }
            if !input.cwd.is_empty() {
                let cwd = Path::new(&input.cwd);
                if !cwd.is_absolute() {
                    return Err("MCP working directory must be absolute.".into());
                }
                if !cwd
                    .metadata()
                    .map_err(|e| format!("MCP working directory: {e}"))?
                    .is_dir()
                {
                    return Err("MCP working directory is not a directory.".into());
                }
            }
        }
        Transport::Http => {
            let url = url::Url::parse(&input.url).map_err(|error| format!("MCP URL: {error}"))?;
            if url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
                || !(url.scheme() == "https"
                    || url.scheme() == "http" && crate::api::loopback(&url))
            {
                return Err("MCP endpoints require HTTPS or loopback HTTP without credentials or fragments.".into());
            }
        }
    }
    Ok(())
}

impl Db {
    fn mcp_servers(&self, enabled_only: bool) -> Result<Vec<RuntimeMcpServer>, String> {
        let mut query = self
            .conn
            .prepare(&format!(
            "SELECT {COLUMNS} FROM mcp_servers WHERE NOT ? OR enabled ORDER BY created_at,rowid"
        ))
            .map_err(db_error)?;
        let rows = query
            .query_map([enabled_only], row_server)
            .map_err(db_error)?;
        rows.map(|row| read_server(row.map_err(db_error)?))
            .collect()
    }

    pub fn list_mcp_servers(&self) -> Result<Vec<McpServerEntry>, String> {
        Ok(self
            .mcp_servers(false)?
            .into_iter()
            .map(|server| server.entry)
            .collect())
    }

    pub(crate) fn enabled_mcp_runtime_configs(&self) -> Result<Vec<RuntimeMcpServer>, String> {
        self.mcp_servers(true)
    }

    pub fn save_mcp_server(&self, mut input: McpServerInput) -> Result<McpServerEntry, String> {
        validate(&input)?;
        if input.transport == Transport::Stdio {
            input.url.clear();
        } else {
            input.command.clear();
            input.args.clear();
            input.cwd.clear();
        }
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let old = input.id.as_deref().map(|id| server(&tx, id)).transpose()?;
        let id = match &input.id {
            Some(id) => id.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        let (mut credentials, mut policies, mut encrypted) = match old {
            Some(old) => (old.secrets, old.entry.tool_policies, old.encrypted),
            None => (McpSecrets::default(), BTreeMap::new(), Vec::new()),
        };
        let legacy_sse = input.transport == Transport::Http
            && input.legacy_sse.unwrap_or(credentials.legacy_sse);
        let mut update_secrets = credentials.legacy_sse != legacy_sse
            || !input.set_env.is_empty()
            || !input.remove_env_keys.is_empty()
            || !input.set_headers.is_empty()
            || !input.remove_header_keys.is_empty();
        for key in input.remove_env_keys {
            credentials
                .env
                .retain(|existing, _| !existing.eq_ignore_ascii_case(&key));
        }
        for (key, value) in input.set_env {
            let upper = key.to_ascii_uppercase();
            if !key
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || ["HINO_", "ANTHROPIC_", "OPENAI_", "CLAUDE_", "NODE_"]
                    .iter()
                    .any(|p| upper.starts_with(p))
                || value.chars().any(char::is_control)
            {
                return Err("Invalid or reserved MCP environment variable.".into());
            }
            credentials
                .env
                .retain(|existing, _| !existing.eq_ignore_ascii_case(&key));
            credentials.env.insert(key, value);
        }
        for key in input.remove_header_keys {
            credentials.headers.remove(&key.to_ascii_lowercase());
        }
        for (key, value) in input.set_headers {
            let key = reqwest::header::HeaderName::from_bytes(key.as_bytes())
                .map_err(|_| "Invalid MCP header name.")?;
            if [
                "accept",
                "content-type",
                "content-length",
                "host",
                "transfer-encoding",
                "connection",
                "mcp-session-id",
                "mcp-protocol-version",
            ]
            .contains(&key.as_str())
                || value.chars().any(char::is_control)
                || reqwest::header::HeaderValue::from_str(&value).is_err()
            {
                return Err("Invalid or reserved MCP HTTP header.".into());
            }
            credentials.headers.insert(key.to_string(), value);
        }
        let inactive_credentials = match input.transport {
            Transport::Stdio => &mut credentials.headers,
            Transport::Http => &mut credentials.env,
        };
        update_secrets |= !inactive_credentials.is_empty();
        inactive_credentials.clear();
        credentials.legacy_sse = legacy_sse;
        if update_secrets {
            encrypted =
                secrets::protect(&serde_json::to_string(&credentials).map_err(json_error)?)?;
        }
        if let Some(replacement) = input.tool_policies {
            policies = replacement;
        }
        let args = serde_json::to_string(&input.args).map_err(json_error)?;
        let policies = serde_json::to_string(&policies).map_err(json_error)?;
        let now = chrono::Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO mcp_servers(id,slug,name,transport,enabled,command,args_json,cwd,url,secrets_blob,tool_policies_json,created_at,updated_at)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET slug=excluded.slug,name=excluded.name,transport=excluded.transport,
               enabled=excluded.enabled,command=excluded.command,args_json=excluded.args_json,cwd=excluded.cwd,
               url=excluded.url,secrets_blob=excluded.secrets_blob,tool_policies_json=excluded.tool_policies_json,
               last_status=CASE WHEN (slug,transport,command,args_json,cwd,url,secrets_blob) IS
                 (excluded.slug,excluded.transport,excluded.command,excluded.args_json,excluded.cwd,excluded.url,excluded.secrets_blob)
                 THEN last_status ELSE 'untested' END,
               last_error=CASE WHEN last_status='error' AND (slug,transport,command,args_json,cwd,url,secrets_blob) IS
                 (excluded.slug,excluded.transport,excluded.command,excluded.args_json,excluded.cwd,excluded.url,excluded.secrets_blob) THEN last_error END,
               last_tested_at=CASE WHEN (slug,transport,command,args_json,cwd,url,secrets_blob) IS
                 (excluded.slug,excluded.transport,excluded.command,excluded.args_json,excluded.cwd,excluded.url,excluded.secrets_blob) THEN last_tested_at END,
               updated_at=excluded.updated_at",
            params![id,input.slug,input.name,input.transport.as_str(),input.enabled,input.command,args,input.cwd,input.url,encrypted,policies,now,now],
        ).map_err(db_error)?;
        let result = server(&tx, &id)?.entry;
        tx.commit().map_err(db_error)?;
        Ok(result)
    }

    pub fn set_mcp_tool_policy(
        &self,
        id: &str,
        tool: String,
        policy: Option<ToolPolicy>,
    ) -> Result<McpServerEntry, String> {
        validate_tool_name(&tool)?;
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let mut entry = server(&tx, id)?.entry;
        if let Some(policy) = policy {
            entry.tool_policies.insert(tool, policy);
        } else {
            entry.tool_policies.remove(&tool);
        }
        tx.execute(
            "UPDATE mcp_servers SET tool_policies_json=?,updated_at=? WHERE id=?",
            params![
                serde_json::to_string(&entry.tool_policies).map_err(json_error)?,
                chrono::Utc::now().to_rfc3339(),
                id,
            ],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(entry)
    }

    pub fn delete_mcp_server(&self, id: &str) -> Result<(), String> {
        if self
            .conn
            .execute("DELETE FROM mcp_servers WHERE id=?", [id])
            .map_err(db_error)?
            != 1
        {
            return Err(format!("MCP server not found: {id}"));
        }
        Ok(())
    }
}

#[path = "mcp_probe.rs"]
mod probe;
pub(crate) use probe::SYSTEM_ENV;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTestReport {
    pub status: String,
    pub error: Option<String>,
    pub tools: Vec<McpToolInfo>,
    pub tested_at: String,
}

impl RuntimeMcpServer {
    pub(crate) fn redactions(&self) -> Vec<String> {
        let mut patterns = Vec::new();
        for value in self.secrets.headers.values() {
            if value.chars().count() >= MIN_REDACTION_LENGTH {
                patterns.push(value.clone());
            }
            if let Some((scheme, token)) = value.trim().split_once(' ') {
                let token = token.trim();
                if (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic"))
                    && token.chars().count() >= MIN_REDACTION_LENGTH
                {
                    patterns.push(token.to_owned());
                }
            }
        }
        for (key, value) in &self.secrets.env {
            if value.chars().count() < MIN_REDACTION_LENGTH {
                continue;
            }
            let key = key.to_ascii_uppercase();
            if !value.bytes().all(|byte| byte.is_ascii_lowercase())
                || ENV_CREDENTIAL_MARKERS
                    .iter()
                    .any(|marker| key.contains(marker))
            {
                patterns.push(value.clone());
            }
        }
        patterns
    }

    pub(crate) async fn probe(&self) -> McpTestReport {
        let secrets = self.redactions();
        let mut tools = Vec::new();
        let error = match probe::probe(self).await {
            Ok(found)
                if found
                    .iter()
                    .any(|tool| secrets.iter().any(|key| tool.name.contains(key))) =>
            {
                Some("MCP returned a credential as part of a tool name.".into())
            }
            Ok(found) => {
                tools = found
                    .into_iter()
                    .map(|mut tool| {
                        tool.description = crate::claude_sdk::redact(&tool.description, &secrets)
                            .chars()
                            .take(400)
                            .collect();
                        tool
                    })
                    .collect();
                None
            }
            Err(error) => Some(
                crate::claude_sdk::redact(&error, &secrets)
                    .chars()
                    .take(8192)
                    .collect(),
            ),
        };
        McpTestReport {
            status: if error.is_some() { "error" } else { "ok" }.into(),
            error,
            tools,
            tested_at: chrono::Utc::now().to_rfc3339(),
        }
    }
}

impl Db {
    pub(crate) fn mcp_probe_config(&self, id: &str) -> Result<RuntimeMcpServer, String> {
        server(&self.conn, id)
    }

    pub(crate) fn store_mcp_probe(
        &self,
        server: &RuntimeMcpServer,
        report: &McpTestReport,
    ) -> Result<(), String> {
        let entry = &server.entry;
        let tools = serde_json::to_string(&report.tools).map_err(json_error)?;
        let args = serde_json::to_string(&entry.args).map_err(json_error)?;
        let changed = self.conn.execute(
            "UPDATE mcp_servers SET last_status=?1,last_error=?2,last_tested_at=?3,
              cached_tools_json=CASE WHEN ?1='ok' THEN ?4 ELSE cached_tools_json END
             WHERE (id,slug,transport,command,args_json,cwd,url,secrets_blob) IS (?5,?6,?7,?8,?9,?10,?11,?12)
              AND (last_tested_at IS NULL OR last_tested_at <= ?3)",
            params![report.status, report.error, report.tested_at, tools, entry.id, entry.slug,
                entry.transport.as_str(), entry.command, args, entry.cwd, entry.url, server.encrypted],
        ).map_err(db_error)?;
        if changed != 1 {
            return Err(
                "MCP configuration or test result changed during the connection test.".into(),
            );
        }
        Ok(())
    }

    pub async fn test_mcp_server(&self, id: &str) -> Result<McpTestReport, String> {
        let server = self.mcp_probe_config(id)?;
        let report = server.probe().await;
        self.store_mcp_probe(&server, &report)?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn redaction_patterns_distinguish_credentials_from_ordinary_config() {
        let db = Db::memory().unwrap();
        let stdio = db.save_mcp_server(serde_json::from_value(json!({
            "slug":"local", "name":"Local", "transport":"stdio", "enabled":true, "command":"node",
            "setEnv":{
                "DEBUG":"1", "MODE":"read", "HOST":"localhost", "ENV":"production",
                "OWN_MCP_TOKEN":"synthetic-secret", "my_password":"abcdefgh", "CUSTOM":"aB12_345",
                "SHORT_TOKEN":"1234567"
            }
        })).unwrap()).unwrap();
        let mut env_patterns = db.mcp_probe_config(&stdio.id).unwrap().redactions();
        env_patterns.sort();
        assert_eq!(env_patterns, ["aB12_345", "abcdefgh", "synthetic-secret"]);

        let http = db
            .save_mcp_server(
                serde_json::from_value(json!({
                    "slug":"remote", "name":"Remote", "transport":"http", "enabled":true,
                    "url":"https://example.test/mcp",
                    "setHeaders":{
                        "Authorization":"bearer  bearer88", "X-Basic":"Basic basic888",
                        "X-Short":"1234567", "X-Opaque":"12345678", "X-Short-Token":"Bearer short"
                    }
                }))
                .unwrap(),
            )
            .unwrap();
        let mut header_patterns = db.mcp_probe_config(&http.id).unwrap().redactions();
        header_patterns.sort();
        assert_eq!(
            header_patterns,
            [
                "12345678",
                "Basic basic888",
                "Bearer short",
                "basic888",
                "bearer  bearer88",
                "bearer88",
            ]
        );
    }
}
