//! Structured agent runs, message blocks, artifacts, and safe workspace file browsing/previews.
use crate::{
    chat::AppState,
    db::Db,
    models::{id, now, AgentRun, Artifact, Message, MessageBlock},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tokio::io::AsyncReadExt;

const MAX_IMAGE_PREVIEW_BYTES: usize = 16 * 1024 * 1024;
const MAX_MEDIA_PREVIEW_BYTES: usize = 24 * 1024 * 1024;
const MAX_TEXT_PREVIEW_BYTES: usize = 512 * 1024;
const MAX_WORKSPACE_ENTRIES: usize = 400;

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileEntry {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub byte_size: u64,
    pub kind: String,
    pub mime_type: String,
    pub modified_at: Option<String>,
}

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceListing {
    pub root_label: String,
    pub rel_path: String,
    pub entries: Vec<WorkspaceFileEntry>,
    pub truncated: bool,
}

fn message_block_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageBlock> {
                let raw: String = r.get(6)?;
                let payload = serde_json::from_str(&raw).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(error))
                })?;
                Ok(MessageBlock {
                    id: r.get(0)?,
                    message_id: r.get(1)?,
                    run_id: r.get(2)?,
                    seq: r.get(3)?,
                    kind: r.get(4)?,
                    status: r.get(5)?,
                    payload,
                    created_at: r.get(7)?,
                    updated_at: r.get(8)?,
                })
}

pub fn classify_file(path: &Path) -> (&'static str, &'static str, Option<&'static str>) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => ("image", "image/png", None),
        "jpg" | "jpeg" => ("image", "image/jpeg", None),
        "webp" => ("image", "image/webp", None),
        "gif" => ("image", "image/gif", None),
        "svg" => ("image", "image/svg+xml", None),
        "mp4" => ("video", "video/mp4", None),
        "webm" => ("video", "video/webm", None),
        "mp3" => ("audio", "audio/mpeg", None),
        "wav" => ("audio", "audio/wav", None),
        "ogg" => ("audio", "audio/ogg", None),
        "pdf" => ("pdf", crate::attachments::PDF, None),
        "docx" => ("file", crate::attachments::DOCX, None),
        "xlsx" => ("table", crate::attachments::XLSX, None),
        "csv" => ("table", "text/csv", Some("csv")),
        "md" | "markdown" => ("markdown", "text/markdown", Some("markdown")),
        "html" | "htm" => ("html", "text/html", Some("html")),
        "json" => ("code", "application/json", Some("json")),
        "ts" | "tsx" => ("code", "text/typescript", Some("typescript")),
        "js" | "jsx" | "mjs" | "cjs" => ("code", "text/javascript", Some("javascript")),
        "rs" => ("code", "text/x-rust", Some("rust")),
        "py" => ("code", "text/x-python", Some("python")),
        "css" => ("code", "text/css", Some("css")),
        "sql" => ("code", "text/x-sql", Some("sql")),
        "toml" => ("code", "text/x-toml", Some("toml")),
        "yaml" | "yml" => ("code", "text/yaml", Some("yaml")),
        "xml" => ("code", "text/xml", Some("xml")),
        "sh" | "ps1" | "bat" => ("code", "text/plain", Some("shell")),
        "txt" | "log" | "env" | "ini" => ("file", "text/plain", Some("plaintext")),
        _ => ("file", "application/octet-stream", None),
    }
}

pub fn valid_rel_path(rel_path: &str) -> Result<PathBuf, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(PathBuf::new());
    }
    if trimmed.contains('\0') {
        return Err("路径包含非法字符。".into());
    }
    let normalized = trimmed.replace('\\', "/");
    let mut out = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("路径超出当前工作目录边界，已拒绝访问。".into());
            }
        }
    }
    Ok(out)
}

pub(crate) fn ensure_within(root: &Path, candidate: &Path) -> Result<PathBuf, String> {
    let canonical_root = dunce::canonicalize(root).map_err(|_| "无法访问目标目录。")?;
    let canonical_target = dunce::canonicalize(candidate).map_err(|_| "目标文件不存在或无法读取。")?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err("路径超出允许的目录边界，已拒绝访问。".into());
    }
    Ok(canonical_target)
}

impl Db {
    pub fn artifacts_dir(&self) -> Result<PathBuf, String> {
        let dir = self
            .conn
            .path()
            .and_then(|p| Path::new(p).parent())
            .ok_or("产物存储需要磁盘会话数据库。")?
            .join("artifacts");
        std::fs::create_dir_all(&dir).map_err(|_| "无法创建产物存储目录。")?;
        Ok(dir)
    }

    pub fn effective_workspace(&self, conversation_id: &str) -> Result<(PathBuf, String), String> {
        if let Some(path) = self.conversation_workspace(conversation_id)? {
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            return Ok((path, label));
        }
        let path = self
            .agent_workspace()
            .ok_or_else(|| "工作目录需要磁盘会话数据库。".to_string())?;
        std::fs::create_dir_all(&path).map_err(|_| "无法创建默认执行目录。")?;
        Ok((path, "默认目录".into()))
    }

    pub fn create_agent_run(
        &self,
        run_id: &str,
        conversation_id: &str,
        bot_id: &str,
        assistant_message_id: &str,
        engine: &str,
        model_label: &str,
    ) -> Result<AgentRun, String> {
        let started_at = now();
        self.conn
            .execute(
                "INSERT INTO agent_runs(id,conversation_id,bot_id,assistant_message_id,engine,model_label,status,started_at)
                 VALUES(?1,?2,?3,?4,?5,?6,'running',?7)",
                params![
                    run_id,
                    conversation_id,
                    bot_id,
                    assistant_message_id,
                    engine,
                    model_label,
                    started_at
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(AgentRun {
            id: run_id.to_owned(),
            conversation_id: conversation_id.to_owned(),
            bot_id: bot_id.to_owned(),
            assistant_message_id: assistant_message_id.to_owned(),
            engine: engine.to_owned(),
            model_label: model_label.to_owned(),
            status: "running".into(),
            plan_json: None,
            input_tokens: None,
            output_tokens: None,
            error: None,
            started_at,
            finished_at: None,
        })
    }

    pub fn finish_agent_run(
        &self,
        run_id: &str,
        status: &str,
        error: Option<&str>,
        input_tokens: Option<i64>,
        output_tokens: Option<i64>,
    ) -> Result<(), String> {
        let finished_at = now();
        self.conn
            .execute(
                "UPDATE agent_runs SET status=?2, error=?3, input_tokens=COALESCE(?4,input_tokens),
                 output_tokens=COALESCE(?5,output_tokens), finished_at=?6 WHERE id=?1",
                params![run_id, status, error, input_tokens, output_tokens, finished_at],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_agent_runs(&self, conversation_id: &str) -> Result<Vec<AgentRun>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,conversation_id,bot_id,assistant_message_id,engine,model_label,status,
                        plan_json,input_tokens,output_tokens,error,started_at,finished_at
                 FROM agent_runs WHERE conversation_id=?1 ORDER BY started_at DESC LIMIT 100",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([conversation_id], |r| {
                let plan: Option<String> = r.get(7)?;
                Ok(AgentRun {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    bot_id: r.get(2)?,
                    assistant_message_id: r.get(3)?,
                    engine: r.get(4)?,
                    model_label: r.get(5)?,
                    status: r.get(6)?,
                    plan_json: plan.and_then(|s| serde_json::from_str(&s).ok()),
                    input_tokens: r.get(8)?,
                    output_tokens: r.get(9)?,
                    error: r.get(10)?,
                    started_at: r.get(11)?,
                    finished_at: r.get(12)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn next_block_seq(&self, message_id: &str) -> Result<i64, String> {
        let max_seq: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM message_blocks WHERE message_id=?1",
                [message_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(max_seq + 1)
    }

    pub fn upsert_message_block(&self, block: &MessageBlock) -> Result<(), String> {
        let payload_json =
            serde_json::to_string(&block.payload).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO message_blocks(id,message_id,run_id,seq,kind,status,payload_json,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
                 ON CONFLICT(id) DO UPDATE SET
                   status=excluded.status,
                   payload_json=excluded.payload_json,
                   updated_at=excluded.updated_at",
                params![
                    block.id,
                    block.message_id,
                    block.run_id,
                    block.seq,
                    block.kind,
                    block.status,
                    payload_json,
                    block.created_at,
                    block.updated_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn upsert_plan_block(&self, block: &MessageBlock) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        self.upsert_message_block(block)?;
        if let Some(run_id) = &block.run_id {
            let payload = serde_json::to_string(&block.payload).map_err(|e| e.to_string())?;
            if tx.execute("UPDATE agent_runs SET plan_json=? WHERE id=? AND assistant_message_id=?",
                params![payload, run_id, block.message_id]).map_err(|e| e.to_string())? != 1
            {
                return Err("计划所属的 Agent 运行记录不存在。".into());
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn populate_message_blocks(&self, messages: &mut [Message]) -> Result<(), String> {
        if messages.is_empty() {
            return Ok(());
        }
        let placeholders = vec!["?"; messages.len()].join(",");
        let sql = format!(
            "SELECT id,message_id,run_id,seq,kind,status,payload_json,created_at,updated_at
             FROM message_blocks
             WHERE message_id IN ({placeholders})
             ORDER BY message_id, seq ASC"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        let rows = stmt
            .query_map(rusqlite::params_from_iter(ids.iter().copied()), message_block_from_row)
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;

        let mut by_message: HashMap<String, Vec<MessageBlock>> = HashMap::new();
        for block in rows {
            by_message
                .entry(block.message_id.clone())
                .or_default()
                .push(block);
        }

        let run_sql = format!(
            "SELECT assistant_message_id, id FROM agent_runs WHERE assistant_message_id IN ({placeholders})"
        );
        let mut run_stmt = self.conn.prepare(&run_sql).map_err(|e| e.to_string())?;
        let runs = run_stmt
            .query_map(rusqlite::params_from_iter(ids.iter().copied()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<HashMap<String, String>>>()
            .map_err(|e| e.to_string())?;

        for msg in messages.iter_mut() {
            if let Some(blocks) = by_message.remove(&msg.id) {
                msg.blocks = blocks;
            }
            if let Some(run_id) = runs.get(&msg.id) {
                msg.run_id = Some(run_id.clone());
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn register_artifact(
        &self,
        conversation_id: &str,
        bot_id: &str,
        run_id: Option<&str>,
        message_id: Option<&str>,
        kind: &str,
        title: &str,
        mime_type: &str,
        byte_size: u64,
        storage_path: &str,
        source_kind: &str,
    ) -> Result<Artifact, String> {
        let prev_version: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM artifacts
                 WHERE conversation_id=?1 AND source_kind=?2 AND storage_path=?3",
                params![conversation_id, source_kind, storage_path],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let artifact = Artifact {
            id: id(),
            conversation_id: conversation_id.to_owned(),
            bot_id: bot_id.to_owned(),
            run_id: run_id.map(str::to_owned),
            message_id: message_id.map(str::to_owned),
            kind: kind.to_owned(),
            title: title.to_owned(),
            mime_type: mime_type.to_owned(),
            byte_size,
            storage_path: storage_path.to_owned(),
            source_kind: source_kind.to_owned(),
            version: prev_version + 1,
            created_at: now(),
        };
        self.conn
            .execute(
                "INSERT INTO artifacts(id,conversation_id,bot_id,run_id,message_id,kind,title,mime_type,byte_size,storage_path,source_kind,version,created_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    artifact.id,
                    artifact.conversation_id,
                    artifact.bot_id,
                    artifact.run_id,
                    artifact.message_id,
                    artifact.kind,
                    artifact.title,
                    artifact.mime_type,
                    artifact.byte_size as i64,
                    artifact.storage_path,
                    artifact.source_kind,
                    artifact.version,
                    artifact.created_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(artifact)
    }

    pub fn list_artifacts(&self, conversation_id: &str) -> Result<Vec<Artifact>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id,conversation_id,bot_id,run_id,message_id,kind,title,mime_type,byte_size,storage_path,source_kind,version,created_at
                 FROM artifacts WHERE conversation_id=?1 ORDER BY created_at DESC, version DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([conversation_id], |r| {
                Ok(Artifact {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    bot_id: r.get(2)?,
                    run_id: r.get(3)?,
                    message_id: r.get(4)?,
                    kind: r.get(5)?,
                    title: r.get(6)?,
                    mime_type: r.get(7)?,
                    byte_size: r.get::<_, i64>(8)?.max(0) as u64,
                    storage_path: r.get(9)?,
                    source_kind: r.get(10)?,
                    version: r.get(11)?,
                    created_at: r.get(12)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn get_artifact(&self, artifact_id: &str) -> Result<Artifact, String> {
        self.conn
            .query_row(
                "SELECT id,conversation_id,bot_id,run_id,message_id,kind,title,mime_type,byte_size,storage_path,source_kind,version,created_at
                 FROM artifacts WHERE id=?1",
                [artifact_id],
                |r| {
                    Ok(Artifact {
                        id: r.get(0)?,
                        conversation_id: r.get(1)?,
                        bot_id: r.get(2)?,
                        run_id: r.get(3)?,
                        message_id: r.get(4)?,
                        kind: r.get(5)?,
                        title: r.get(6)?,
                        mime_type: r.get(7)?,
                        byte_size: r.get::<_, i64>(8)?.max(0) as u64,
                        storage_path: r.get(9)?,
                        source_kind: r.get(10)?,
                        version: r.get(11)?,
                        created_at: r.get(12)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "产物不存在或已删除。".into())
    }

    pub(crate) fn media_artifact_events(
        &self, job: &crate::media_jobs::MediaJob,
    ) -> Result<(Artifact, MessageBlock), String> {
        let output = job.output_path.as_deref().ok_or("已完成的媒体任务缺少产物路径。")?;
        let message = job.message_id.as_deref().ok_or("媒体任务未绑定本轮消息。")?;
        let block = self.conn.query_row(
            "SELECT id,message_id,run_id,seq,kind,status,payload_json,created_at,updated_at
             FROM message_blocks WHERE message_id=? AND kind='artifact_ref'
             AND json_extract(payload_json,'$.mediaJobId')=?",
            params![message, job.id], message_block_from_row,
        ).map_err(|e| format!("无法读取媒体产物块：{e}"))?;
        let artifact_id = block.payload["artifactId"].as_str().ok_or("媒体产物块缺少产物标识。")?;
        let artifact = self.get_artifact(artifact_id)?;
        if artifact.storage_path != output {
            return Err("媒体产物与任务路径不匹配。".into());
        }
        Ok((artifact, block))
    }

    pub fn resolve_artifact_path(&self, artifact: &Artifact) -> Result<PathBuf, String> {
        match artifact.source_kind.as_str() {
            "managed" => {
                let root = self.artifacts_dir()?;
                let rel = valid_rel_path(&artifact.storage_path)?;
                ensure_within(&root, &root.join(rel))
            }
            "media" => {
                let job_id: String = self.conn.query_row(
                    "SELECT id FROM media_jobs WHERE conversation_id=? AND output_path=? AND status='committed'",
                    params![artifact.conversation_id, artifact.storage_path], |row| row.get(0),
                ).map_err(|error| format!("找不到产物对应的已完成媒体任务：{error}"))?;
                let stored = self.stored_media_job(&job_id)?;
                crate::chat::AppState::authorize_media_output(self, &stored)?;
                let root = self.media_output_dir()?;
                let rel = valid_rel_path(&artifact.storage_path)?;
                ensure_within(&root, &root.join(rel))
            }
            "workspace" => {
                let (root, _) = self.effective_workspace(&artifact.conversation_id)?;
                let candidate = PathBuf::from(&artifact.storage_path);
                let target = if candidate.is_absolute() {
                    candidate
                } else {
                    root.join(valid_rel_path(&artifact.storage_path)?)
                };
                ensure_within(&root, &target)
            }
            _ => Err("不支持的产物来源类型。".into()),
        }
    }

    pub fn list_workspace_files(
        &self,
        conversation_id: &str,
        rel_path: Option<&str>,
    ) -> Result<WorkspaceListing, String> {
        let (root, root_label) = self.effective_workspace(conversation_id)?;
        let rel = valid_rel_path(rel_path.unwrap_or(""))?;
        let dir = if rel.as_os_str().is_empty() {
            ensure_within(&root, &root)?
        } else {
            ensure_within(&root, &root.join(&rel))?
        };
        if !dir.is_dir() {
            return Err("目标路径不是文件夹。".into());
        }
        let mut entries = Vec::new();
        let mut truncated = false;
        let read_dir = std::fs::read_dir(&dir).map_err(|_| "无法读取工作目录内容。")?;
        for item in read_dir {
            let Ok(entry) = item else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if matches!(
                name.as_str(),
                ".git" | "node_modules" | "target" | ".next" | "__pycache__"
            ) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let is_dir = meta.is_dir();
            let entry_rel = if rel.as_os_str().is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel.to_string_lossy().replace('\\', "/"), name)
            };
            let (kind, mime_type, _) = if is_dir {
                ("folder", "inode/directory", None)
            } else {
                classify_file(&entry.path())
            };
            let modified_at = meta
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
            entries.push(WorkspaceFileEntry {
                name,
                rel_path: entry_rel,
                is_dir,
                byte_size: if is_dir { 0 } else { meta.len() },
                kind: kind.into(),
                mime_type: mime_type.into(),
                modified_at,
            });
            if entries.len() >= MAX_WORKSPACE_ENTRIES {
                truncated = true;
                break;
            }
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(WorkspaceListing {
            root_label,
            rel_path: rel.to_string_lossy().replace('\\', "/"),
            entries,
            truncated,
        })
    }

    pub fn resolve_workspace_file(
        &self,
        conversation_id: &str,
        rel_path: &str,
    ) -> Result<PathBuf, String> {
        let (root, _) = self.effective_workspace(conversation_id)?;
        let rel = valid_rel_path(rel_path)?;
        if rel.as_os_str().is_empty() {
            return Err("请指定要查看的文件路径。".into());
        }
        let target = ensure_within(&root, &root.join(rel))?;
        if !target.is_file() {
            return Err("目标路径不是文件。".into());
        }
        Ok(target)
    }
}

async fn read_bounded(path: &Path, limit: usize) -> Result<(Vec<u8>, bool), String> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| "无法打开目标文件。")?;
    let mut buf = Vec::new();
    let mut handle = file.take((limit + 1) as u64);
    handle
        .read_to_end(&mut buf)
        .await
        .map_err(|_| "无法读取目标文件内容。")?;
    let truncated = buf.len() > limit;
    if truncated {
        buf.truncate(limit);
    }
    Ok((buf, truncated))
}

pub async fn preview_file(
    path: &Path,
    mime_type: Option<&str>,
    page: Option<u32>,
    sheet: Option<&str>,
) -> Result<Value, String> {
    let (classified_kind, classified_mime, language) = classify_file(path);
    let mime = mime_type
        .filter(|m| !m.is_empty() && *m != "application/octet-stream")
        .unwrap_or(classified_mime);
    if matches!(
        mime,
        crate::attachments::PDF | crate::attachments::DOCX | crate::attachments::XLSX
    ) {
        return crate::attachment_readers::preview(path, mime, page, sheet).await;
    }
    if mime.starts_with("image/") {
        let (bytes, truncated) = read_bounded(path, MAX_IMAGE_PREVIEW_BYTES).await?;
        if truncated {
            return Err("图片体积超过 16 MiB 预览上限，请使用系统应用打开。".into());
        }
        return Ok(json!({
            "kind": "image",
            "mime": mime,
            "base64": STANDARD.encode(bytes),
        }));
    }
    if mime.starts_with("video/") || mime.starts_with("audio/") {
        let (bytes, truncated) = read_bounded(path, MAX_MEDIA_PREVIEW_BYTES).await?;
        if truncated {
            return Err("音视频体积超过 24 MiB 内置预览上限，请使用系统播放器打开。".into());
        }
        return Ok(json!({
            "kind": if mime.starts_with("video/") { "video" } else { "audio" },
            "mime": mime,
            "base64": STANDARD.encode(bytes),
        }));
    }
    if mime == "text/html" {
        let (bytes, truncated) = read_bounded(path, MAX_TEXT_PREVIEW_BYTES).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        return Ok(json!({
            "kind": "html",
            "mime": mime,
            "text": text,
            "truncated": truncated,
        }));
    }
    if mime == "text/markdown" {
        let (bytes, truncated) = read_bounded(path, MAX_TEXT_PREVIEW_BYTES).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        return Ok(json!({
            "kind": "markdown",
            "mime": mime,
            "text": text,
            "truncated": truncated,
        }));
    }
    if mime.starts_with("text/") || mime == "application/json" || classified_kind == "code" {
        let (bytes, truncated) = read_bounded(path, MAX_TEXT_PREVIEW_BYTES).await?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        return Ok(json!({
            "kind": if classified_kind == "code" { "code" } else { "text" },
            "mime": mime,
            "language": language,
            "text": text,
            "truncated": truncated,
        }));
    }
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| "无法读取文件信息。")?;
    Ok(json!({
        "kind": "unsupported",
        "mime": mime,
        "byteSize": meta.len(),
        "message": "该文件类型暂不支持内置预览，可使用系统软件打开。",
    }))
}

#[tauri::command]
pub(crate) fn list_artifacts(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<Artifact>, String> {
    state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.list_artifacts(&conversation_id)
    })
}

#[tauri::command]
pub(crate) fn list_agent_runs(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<Vec<AgentRun>, String> {
    state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.list_agent_runs(&conversation_id)
    })
}

#[tauri::command]
pub(crate) async fn read_artifact_preview(
    state: State<'_, AppState>,
    artifact_id: String,
    page: Option<u32>,
    sheet: Option<String>,
) -> Result<Value, String> {
    let (artifact, path) = state.with_db(|db| {
        let artifact = db.get_artifact(&artifact_id)?;
        let path = db.resolve_artifact_path(&artifact)?;
        Ok((artifact, path))
    })?;
    preview_file(&path, Some(&artifact.mime_type), page, sheet.as_deref()).await
}

#[tauri::command]
pub(crate) async fn read_media_output_preview(
    state: State<'_, AppState>,
    conversation_id: String,
    job_id: String,
) -> Result<Value, String> {
    let path = state.media_output_path(&conversation_id, &job_id)?;
    preview_file(&path, None, None, None).await
}

#[tauri::command]
pub(crate) fn open_artifact(
    app: AppHandle,
    state: State<'_, AppState>,
    artifact_id: String,
) -> Result<(), String> {
    let path = state.with_db(|db| {
        let artifact = db.get_artifact(&artifact_id)?;
        db.resolve_artifact_path(&artifact)
    })?;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|_| "无法使用系统默认程序打开产物。".into())
}

#[tauri::command]
pub(crate) fn reveal_artifact_in_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    artifact_id: String,
) -> Result<(), String> {
    let path = state.with_db(|db| {
        let artifact = db.get_artifact(&artifact_id)?;
        db.resolve_artifact_path(&artifact)
    })?;
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|_| "无法在文件资源管理器中定位该产物。".into())
}

#[tauri::command]
pub(crate) fn list_workspace_files(
    state: State<'_, AppState>,
    conversation_id: String,
    rel_path: Option<String>,
) -> Result<WorkspaceListing, String> {
    state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.list_workspace_files(&conversation_id, rel_path.as_deref())
    })
}

#[tauri::command]
pub(crate) async fn read_workspace_file_preview(
    state: State<'_, AppState>,
    conversation_id: String,
    rel_path: String,
    page: Option<u32>,
    sheet: Option<String>,
) -> Result<Value, String> {
    let path = state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.resolve_workspace_file(&conversation_id, &rel_path)
    })?;
    preview_file(&path, None, page, sheet.as_deref()).await
}

#[tauri::command]
pub(crate) fn open_workspace_file(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
    rel_path: String,
) -> Result<(), String> {
    let path = state.with_db(|db| {
        db.conversation_bot(&conversation_id)?;
        db.resolve_workspace_file(&conversation_id, &rel_path)
    })?;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|_| "无法使用系统默认程序打开文件。".into())
}
