use crate::{
    db::Db,
    models::{id, Attachment, Message},
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub(crate) const MAX_ATTACHMENTS: usize = 12;
pub(crate) const PDF: &str = "application/pdf";
pub(crate) const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
pub(crate) const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const MIB: u64 = 1024 * 1024;
const MAX_CLIPBOARD_BYTES: u64 = 8 * MIB;
const MISSING: &str = "附件不可用，可能已移除、文件缺失或不在这段对话中。";
const FILE_ERROR: &str = "无法读取或保存附件文件。请检查本地文件和可用空间。";
const BAD_FORMAT: &str = "附件内容与扩展名不符，或文件已经损坏。";

#[derive(Clone, Debug, Default)]
pub(crate) struct AttachmentSubmission {
    pub ids: Vec<String>,
    pub draft_id: Option<String>,
    pub submission_id: Option<String>,
    pub retry_user_id: Option<String>,
}

impl AttachmentSubmission {
    pub(crate) fn tracks_commit(&self) -> bool {
        !self.ids.is_empty() || self.retry_user_id.is_some() || self.submission_id.is_some()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.ids.len() > MAX_ATTACHMENTS {
            return Err(format!("一条消息最多可添加 {MAX_ATTACHMENTS} 个附件。"));
        }
        if self.ids.iter().any(|id| !is_id(id))
            || self.ids.iter().collect::<HashSet<_>>().len() != self.ids.len()
            || self.submission_id.as_deref().is_some_and(|id| !is_id(id))
            || self.retry_user_id.as_deref().is_some_and(|id| !is_id(id))
            || self.draft_id.as_deref().is_some_and(|id| !valid_draft(id))
        {
            return Err("附件或草稿标识无效。".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ScopedAttachment {
    pub metadata: Attachment,
    pub source_message_id: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy)]
struct FileKind {
    extension: &'static str,
    media_type: &'static str,
    limit: u64,
}

fn file_kind(name: &str) -> Result<FileKind, String> {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let (extension, media_type, limit) = match extension.as_str() {
        "png" => ("png", "image/png", 8 * MIB),
        "jpg" | "jpeg" => ("jpg", "image/jpeg", 8 * MIB),
        "webp" => ("webp", "image/webp", 8 * MIB),
        "wav" => ("wav", "audio/wav", 20 * MIB),
        "mp3" => ("mp3", "audio/mpeg", 20 * MIB),
        "mp4" => ("mp4", "video/mp4", 20 * MIB),
        "pdf" => ("pdf", PDF, 64 * MIB),
        "txt" => ("txt", "text/plain", 8 * MIB),
        "md" | "markdown" => ("md", "text/markdown", 8 * MIB),
        "csv" => ("csv", "text/csv", 8 * MIB),
        "docx" => ("docx", DOCX, 32 * MIB),
        "xlsx" => ("xlsx", XLSX, 32 * MIB),
        _ => {
            return Err(
                "请选择支持的图片、音频、视频或文档文件。".into(),
            )
        }
    };
    Ok(FileKind {
        extension,
        media_type,
        limit,
    })
}

fn is_id(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}

fn valid_draft(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn storage_key_valid(value: &str) -> bool {
    value.split_once('.').is_some_and(|(id, ext)| {
        is_id(id)
            && matches!(
                ext,
                "png" | "jpg" | "webp" | "wav" | "mp3" | "mp4" | "pdf" | "md" | "txt" | "csv" | "docx" | "xlsx"
            )
    })
}

fn file_error(_: io::Error) -> String {
    FILE_ERROR.into()
}

fn attachment_db_error(_: rusqlite::Error) -> String {
    "无法更新本地附件记录，请重试。".into()
}

fn metadata(row: &Row<'_>, offset: usize) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(offset)?,
        name: row.get(offset + 1)?,
        media_type: row.get(offset + 2)?,
        byte_size: row.get::<_, i64>(offset + 3)? as u64,
    })
}

fn validate_file(file: &mut File, kind: FileKind, size: u64) -> Result<(), String> {
    file.seek(SeekFrom::Start(0)).map_err(file_error)?;
    let mut prefix = [0; 1024];
    let count = usize::try_from(size.min(prefix.len() as u64)).unwrap_or(prefix.len());
    file.read_exact(&mut prefix[..count]).map_err(file_error)?;
    let prefix = &prefix[..count];
    let valid = match kind.extension {
        "png" => prefix.starts_with(b"\x89PNG\r\n\x1a\n") && prefix.get(12..16) == Some(b"IHDR"),
        "jpg" => prefix.starts_with(b"\xff\xd8\xff"),
        "webp" => prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WEBP"),
        "wav" | "mp3" => valid_audio_header(kind.media_type, prefix),
        "mp4" => prefix.get(4..8) == Some(b"ftyp"),
        "pdf" => prefix.windows(5).any(|chunk| chunk == b"%PDF-"),
        "docx" | "xlsx" => {
            file.seek(SeekFrom::Start(0)).map_err(file_error)?;
            let archive = zip::ZipArchive::new(file).map_err(|_| BAD_FORMAT)?;
            let entry = if kind.extension == "docx" {
                "word/document.xml"
            } else {
                "xl/workbook.xml"
            };
            archive.index_for_name("[Content_Types].xml").is_some()
                && archive.index_for_name(entry).is_some()
        }
        _ => {
            let mut content = Vec::with_capacity(size as usize);
            file.seek(SeekFrom::Start(0)).map_err(file_error)?;
            file.read_to_end(&mut content).map_err(file_error)?;
            // UTF-16 with a BOM is supported by the previewer and common on Windows.
            (content.starts_with(&[0xff, 0xfe]) || content.starts_with(&[0xfe, 0xff]))
                && content.len() % 2 == 0
                || !content.contains(&0) && std::str::from_utf8(&content).is_ok()
        }
    };
    valid.then_some(()).ok_or_else(|| BAD_FORMAT.into())
}

pub(crate) fn valid_audio_header(media_type: &str, prefix: &[u8]) -> bool {
    match media_type {
        "audio/wav" => prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WAVE"),
        "audio/mpeg" => prefix.starts_with(b"ID3")
            || matches!(prefix.get(..2), Some([0xff, second]) if second & 0xe0 == 0xe0),
        _ => false,
    }
}

pub(crate) struct StagedAttachment {
    metadata: Attachment,
    key: String,
    file: tempfile::NamedTempFile,
}

impl StagedAttachment {
    pub(crate) fn from_path(root: &Path, path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("附件文件名不可用。")?;
        let kind = file_kind(name)?;
        if !fs::metadata(path).map_err(file_error)?.is_file() {
            return Err("请选择普通文件。".into());
        }
        let source = File::open(path).map_err(file_error)?;
        let attributes = source.metadata().map_err(file_error)?;
        if !attributes.is_file() || attributes.len() > kind.limit {
            return Err(format!(
                "此附件超过 {} MiB，或不是普通文件。",
                kind.limit / MIB
            ));
        }
        Self::copy(root, name, kind, source)
    }

    pub(crate) fn from_bytes(root: &Path, name: &str, bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_CLIPBOARD_BYTES {
            return Err("剪贴板图片超过 8 MiB。".into());
        }
        let kind = file_kind(name)?;
        if !kind.media_type.starts_with("image/") {
            return Err("剪贴板附件必须是 PNG、JPEG 或 WebP 图片。".into());
        }
        Self::copy(root, name, kind, bytes)
    }

    fn copy(root: &Path, name: &str, kind: FileKind, source: impl Read) -> Result<Self, String> {
        if name.trim().is_empty()
            || name.chars().count() > 255
            || name
                .chars()
                .any(|c| c.is_control() || c == '/' || c == '\\')
        {
            return Err("附件文件名不可用。".into());
        }
        let mut file = tempfile::Builder::new()
            .prefix(".import-")
            .suffix(".tmp")
            .tempfile_in(root)
            .map_err(file_error)?;
        let size =
            io::copy(&mut source.take(kind.limit + 1), file.as_file_mut()).map_err(file_error)?;
        if size == 0 {
            return Err("附件为空。".into());
        }
        if size > kind.limit {
            return Err(format!("此附件超过 {} MiB。", kind.limit / MIB));
        }
        validate_file(file.as_file_mut(), kind, size)?;
        file.as_file().sync_all().map_err(file_error)?;
        let id = id();
        let key = format!("{id}.{}", kind.extension);
        Ok(Self {
            metadata: Attachment {
                id,
                name: name.to_owned(),
                media_type: kind.media_type.into(),
                byte_size: size,
            },
            key,
            file,
        })
    }
}

fn managed_path(root: &Path, key: &str, expected_size: u64) -> Result<PathBuf, String> {
    if !storage_key_valid(key) {
        return Err(MISSING.into());
    }
    let path = root.join(key);
    if !fs::symlink_metadata(&path)
        .is_ok_and(|stat| stat.is_file() && !metadata_is_link(&stat) && stat.len() == expected_size)
    {
        return Err(MISSING.into());
    }
    Ok(path)
}

fn remove_import(root: &Path, key: &str) -> bool {
    if !storage_key_valid(key) {
        return false;
    }
    let path = root.join(key);
    match fs::remove_file(&path) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        #[cfg(windows)]
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let Ok(attributes) = fs::symlink_metadata(&path) else {
                return false;
            };
            let mut permissions = attributes.permissions();
            if !attributes.is_file() || metadata_is_link(&attributes) || !permissions.readonly() {
                return false;
            }
            permissions.set_readonly(false);
            fs::set_permissions(&path, permissions).is_ok() && fs::remove_file(&path).is_ok()
        }
        Err(_) => false,
    }
}

fn aged(path: &Path, age: Duration) -> bool {
    path.symlink_metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|elapsed| elapsed >= age)
}

impl Db {
    fn attachment_data_root(&self) -> Result<PathBuf, String> {
        if let Some(directory) = self
            .conn
            .path()
            .filter(|path| !path.is_empty())
            .and_then(|path| Path::new(path).parent())
        {
            return Ok(directory.to_owned());
        }
        let mut temporary = self.attachment_temp_root.borrow_mut();
        if temporary.is_none() {
            *temporary = Some(tempfile::tempdir().map_err(file_error)?);
        }
        Ok(temporary.as_ref().unwrap().path().to_owned())
    }

    fn managed_attachment_directory(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.attachment_data_root()?.join(name);
        fs::create_dir_all(&path).map_err(file_error)?;
        if !fs::symlink_metadata(&path)
            .is_ok_and(|metadata| metadata.is_dir() && !metadata_is_link(&metadata))
        {
            return Err(FILE_ERROR.into());
        }
        path.canonicalize().map_err(file_error)
    }

    pub(crate) fn attachment_storage(&self) -> Result<PathBuf, String> {
        self.managed_attachment_directory("attachments")
    }

    pub(crate) fn attachment_lease_dir(&self) -> Result<PathBuf, String> {
        self.managed_attachment_directory("attachments-turns")
    }

    /// Local store for media operation outputs (images/videos committed by
    /// the host after download). Kept next to attachments but never mixed
    /// into chat attachment authorization.
    pub(crate) fn media_output_dir(&self) -> Result<PathBuf, String> {
        self.managed_attachment_directory("media-output")
    }

    pub(crate) fn publish_attachment(
        &self,
        bot_id: &str,
        draft_id: &str,
        staged: StagedAttachment,
    ) -> Result<Attachment, String> {
        if !valid_draft(draft_id) {
            return Err("草稿标识无效。".into());
        }
        let root = self.attachment_storage()?;
        if staged.file.path().parent() != Some(&root) {
            return Err(FILE_ERROR.into());
        }
        self.bot(bot_id)?;
        let StagedAttachment {
            metadata,
            key,
            file,
        } = staged;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(attachment_db_error)?;
        tx.execute(
            "INSERT INTO attachments(id,bot_id,draft_id,name,media_type,byte_size,storage_key,created_at)
             VALUES(?,?,?,?,?,?,?,?)",
            params![metadata.id, bot_id, draft_id, metadata.name, metadata.media_type,
                metadata.byte_size as i64, key, chrono::Utc::now().timestamp()],
        ).map_err(attachment_db_error)?;
        let mut permissions = file.as_file().metadata().map_err(file_error)?.permissions();
        permissions.set_readonly(true);
        file.as_file()
            .set_permissions(permissions)
            .map_err(file_error)?;
        if let Err(error) = file.persist_noclobber(root.join(&key)) {
            // Windows cannot unlink the temporary name until its attribute is reset.
            let mut permissions = error
                .file
                .as_file()
                .metadata()
                .map_err(file_error)?
                .permissions();
            #[cfg(windows)]
            {
                permissions.set_readonly(false);
                let _ = error.file.as_file().set_permissions(permissions);
            }
            #[cfg(not(windows))]
            let _ = &mut permissions;
            return Err(file_error(error.error));
        }
        if let Err(error) = tx.commit() {
            remove_import(&root, &key);
            return Err(attachment_db_error(error));
        }
        Ok(metadata)
    }

    pub(crate) fn discard_draft_attachment(
        &self,
        bot: &str,
        draft: &str,
        attachment: &str,
    ) -> Result<(), String> {
        if !valid_draft(draft) || !is_id(attachment) {
            return Err(MISSING.into());
        }
        // A delayed discard cannot drop a file already adopted by a message.
        self.conn
            .execute(
                "DELETE FROM attachments WHERE bot_id=? AND draft_id=? AND id=?",
                params![bot, draft, attachment],
            )
            .map_err(attachment_db_error)?;
        self.cleanup_attachment_files();
        Ok(())
    }

    pub(crate) fn attachment_for_preview(
        &self,
        bot: &str,
        conversation: Option<&str>,
        draft: Option<&str>,
        attachment: &str,
    ) -> Result<(Attachment, PathBuf), String> {
        if !is_id(attachment) || draft.is_some_and(|draft| !valid_draft(draft)) {
            return Err(MISSING.into());
        }
        let (item, key): (Attachment, String) = self
            .conn
            .query_row(
                "SELECT a.id,a.name,a.media_type,a.byte_size,a.storage_key
             FROM attachments a LEFT JOIN messages m ON m.id=a.source_message_id
             WHERE a.id=?1 AND a.bot_id=?2 AND (a.draft_id=?3 OR m.conversation_id=?4)",
                params![attachment, bot, draft, conversation],
                |row| Ok((metadata(row, 0)?, row.get(4)?)),
            )
            .optional()
            .map_err(attachment_db_error)?
            .ok_or(MISSING)?;
        let path = managed_path(&self.attachment_storage()?, &key, item.byte_size)?;
        Ok((item, path))
    }

    pub(crate) fn populate_message_attachments(
        &self,
        messages: &mut [Message],
    ) -> Result<(), String> {
        if messages.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = messages.iter().map(|message| &message.id).collect();
        let ids = serde_json::to_string(&ids).map_err(|_| MISSING)?;
        let mut statement = self
            .conn
            .prepare(
                "SELECT r.message_id,a.id,a.name,a.media_type,a.byte_size
             FROM message_attachments r JOIN attachments a ON a.id=r.attachment_id
             WHERE r.message_id IN (SELECT value FROM json_each(?)) ORDER BY r.position",
            )
            .map_err(attachment_db_error)?;
        let rows = statement
            .query_map([ids], |row| {
                Ok((row.get::<_, String>(0)?, metadata(row, 1)?))
            })
            .map_err(attachment_db_error)?;
        let mut grouped: HashMap<_, Vec<_>> = HashMap::new();
        for row in rows {
            let (message, attachment) = row.map_err(attachment_db_error)?;
            grouped.entry(message).or_default().push(attachment);
        }
        for message in messages {
            message.attachments = grouped.remove(&message.id).unwrap_or_default();
        }
        Ok(())
    }

    pub(crate) fn attachment_for_ai(
        &self,
        conversation: &str,
        id: &str,
    ) -> Result<ScopedAttachment, String> {
        self.authorized_attachments(conversation, Some(id), None, None)?
            .pop()
            .ok_or_else(|| MISSING.into())
    }

    pub(crate) fn attachment_catalog(
        &self,
        conversation: &str,
    ) -> Result<Vec<ScopedAttachment>, String> {
        self.authorized_attachments(conversation, None, None, None)
    }

    pub(crate) fn authorized_codex_task_attachments(
        &self,
        conversation: &str,
        origin: &str,
        task: &str,
    ) -> Result<Vec<ScopedAttachment>, String> {
        self.authorized_attachments(conversation, None, Some(origin), Some(task))
    }

    fn authorized_attachments(
        &self,
        conversation: &str,
        id: Option<&str>,
        derived_message: Option<&str>,
        codex_task: Option<&str>,
    ) -> Result<Vec<ScopedAttachment>, String> {
        let bot = self.conversation_bot(conversation)?;
        let store = self.memory_store();
        let scope = store.scope(&bot).map_err(|error| error.to_string())?;
        let restrictions = store
            .restrictions(&scope)
            .map_err(|error| error.to_string())?;
        if !restrictions.holds.is_empty() {
            return Ok(vec![]);
        }
        let mut statement = self
            .conn
            .prepare(
                "SELECT a.id,a.name,a.media_type,a.byte_size,a.storage_key,m.id
             FROM attachments a JOIN messages m ON m.id=a.source_message_id
             JOIN message_attachments r ON r.attachment_id=a.id AND r.message_id=m.id
             LEFT JOIN message_ai_state s ON s.message_id=m.id
             WHERE m.conversation_id=?1 AND a.bot_id=?2 AND (?3 IS NULL OR a.id=?3)
              AND (?4 IS NULL OR EXISTS(SELECT 1 FROM attachment_dependencies d
                 WHERE d.message_id=?4 AND d.attachment_id=a.id AND d.source_message_id=m.id))
              AND (?5 IS NULL OR EXISTS(SELECT 1 FROM codex_task_attachment_sources t
                 WHERE t.task_id=?5 AND t.attachment_id=a.id AND t.source_message_id=m.id))
              AND m.role='user' AND m.status='complete' AND coalesce(s.ai_allowed,1)=1
              AND coalesce(s.privacy_cancelled,0)=0 AND coalesce(s.origin,'chat')='chat'
             ORDER BY m.seq DESC,r.position",
            )
            .map_err(attachment_db_error)?;
        let rows = statement
            .query_map(params![conversation, bot, id, derived_message, codex_task], |row| {
                Ok((
                    metadata(row, 0)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(attachment_db_error)?;
        let mut allowed = Vec::new();
        let mut root = None;
        for row in rows {
            let (metadata, key, source_message_id) = row.map_err(attachment_db_error)?;
            if !restrictions.messages.contains(&source_message_id) {
                let root = match &root {
                    Some(root) => root,
                    None => root.insert(self.attachment_storage()?),
                };
                if let Ok(path) = managed_path(root, &key, metadata.byte_size) {
                    allowed.push(ScopedAttachment {
                        metadata,
                        source_message_id,
                        path,
                    });
                }
            }
        }
        Ok(allowed)
    }

    pub(crate) fn recover_attachment_files(&self) {
        self.cleanup_attachment_files();
        if let Ok(root) = self.attachment_storage() {
            if let Ok(entries) = fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    // A different process may be finishing a staged copy.
                    if !aged(&entry.path(), Duration::from_secs(3600)) {
                        continue;
                    }
                    if name.starts_with(".import-") && name.ends_with(".tmp") {
                        let _ = fs::remove_file(entry.path());
                    } else if storage_key_valid(&name)
                        && self
                            .conn
                            .query_row(
                                "SELECT NOT EXISTS(SELECT 1 FROM attachments WHERE storage_key=?)",
                                [name.as_ref()],
                                |row| row.get::<_, bool>(0),
                            )
                            .unwrap_or(false)
                    {
                        remove_import(&root, &name);
                    }
                }
            }
        }
        self.recover_attachment_leases(Duration::from_secs(3600));
    }

    pub(crate) fn reconcile_attachment_drafts(&self, kept: &[String]) -> Result<(), String> {
        if kept.iter().any(|id| !is_id(id)) {
            return Err("草稿附件记录无效。".into());
        }
        let ids = serde_json::to_string(kept).map_err(|_| "无法检查附件草稿。")?;
        let cutoff = chrono::Utc::now().timestamp() - 3600;
        self.conn
            .execute(
                "DELETE FROM attachments WHERE draft_id IS NOT NULL AND created_at<?1
             AND id NOT IN (SELECT value FROM json_each(?2))",
                params![cutoff, ids],
            )
            .map_err(attachment_db_error)?;
        self.cleanup_attachment_files();
        Ok(())
    }

    pub(crate) fn recover_attachment_leases(&self, grace: Duration) {
        if let Ok(directory) = self.attachment_lease_dir() {
            if let Ok(entries) = fs::read_dir(directory) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().starts_with("turn-")
                        && (grace.is_zero() || aged(&entry.path(), grace))
                        && entry
                            .path()
                            .symlink_metadata()
                            .is_ok_and(|metadata| metadata.is_dir() && !metadata_is_link(&metadata))
                    {
                        #[cfg(windows)]
                        if let Ok(files) = fs::read_dir(entry.path()) {
                            for item in files.flatten() {
                                if let Ok(metadata) = item.path().symlink_metadata() {
                                    if metadata.is_file()
                                        && !metadata_is_link(&metadata)
                                        && metadata.permissions().readonly()
                                    {
                                        let mut permissions = metadata.permissions();
                                        permissions.set_readonly(false);
                                        let _ = fs::set_permissions(item.path(), permissions);
                                    }
                                }
                            }
                        }
                        let _ = fs::remove_dir_all(entry.path());
                    }
                }
            }
        }
    }

    pub(crate) fn cleanup_attachment_files(&self) {
        let keys = self
            .conn
            .prepare("SELECT storage_key FROM attachment_file_cleanup")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            });
        let Ok(keys) = keys else {
            return;
        };
        if keys.is_empty() {
            return;
        }
        let Ok(root) = self.attachment_storage() else {
            return;
        };
        for key in keys {
            if remove_import(&root, &key) {
                let _ = self.conn.execute(
                    "DELETE FROM attachment_file_cleanup WHERE storage_key=?",
                    [&key],
                );
            }
        }
    }
}

fn metadata_is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(crate) struct RetryTurn {
    pub user_id: String,
    pub assistant_id: String,
    pub turn_id: String,
    pub text: String,
    pub attachment_ids: Vec<String>,
}

impl Db {
    pub(crate) fn load_retry_turn(
        &self,
        conversation: &str,
        user: &str,
    ) -> Result<RetryTurn, String> {
        let mut turn = self.conn.query_row(
            "SELECT u.id,a.id,u.turn_id,u.content
             FROM messages u JOIN messages a ON a.conversation_id=u.conversation_id AND a.turn_id=u.turn_id
             LEFT JOIN message_ai_state us ON us.message_id=u.id
             LEFT JOIN message_ai_state ass ON ass.message_id=a.id
             WHERE u.conversation_id=?1 AND u.id=?2 AND u.role='user' AND u.status='complete'
              AND a.role='assistant' AND a.status IN ('error','stopped','interrupted')
              AND coalesce(us.ai_allowed,1)=1 AND coalesce(ass.ai_allowed,1)=1
              AND coalesce(ass.privacy_cancelled,0)=0
              AND NOT EXISTS(SELECT 1 FROM messages later WHERE later.conversation_id=u.conversation_id AND later.role='user' AND later.seq>u.seq)",
            params![conversation, user],
            |row| Ok(RetryTurn {
                user_id: row.get(0)?, assistant_id: row.get(1)?, turn_id: row.get(2)?,
                text: row.get(3)?, attachment_ids: vec![],
            }),
        ).optional().map_err(attachment_db_error)?.ok_or("仅可重试最近一条未完成且仍允许 AI 使用的消息。")?;
        let mut statement = self.conn.prepare(
            "SELECT attachment_id FROM message_attachments WHERE message_id=? ORDER BY position",
        ).map_err(attachment_db_error)?;
        turn.attachment_ids = statement
            .query_map([user], |row| row.get(0))
            .map_err(attachment_db_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(attachment_db_error)?;
        if !self.attachment_sources_valid(conversation, user)? {
            return Err(MISSING.into());
        }
        if turn.text.trim().is_empty() && turn.attachment_ids.is_empty() {
            return Err(MISSING.into());
        }
        Ok(turn)
    }

    pub(crate) fn submission_attachments(
        &self,
        conversation: &str,
        bot: &str,
        submission: &AttachmentSubmission,
    ) -> Result<Vec<Attachment>, String> {
        let mut attachments = Vec::with_capacity(submission.ids.len());
        for id in &submission.ids {
            if let Some(draft) = submission.draft_id.as_deref() {
                if let Ok((metadata, _)) = self.attachment_for_preview(bot, None, Some(draft), id) {
                    attachments.push(metadata);
                    continue;
                }
            }
            attachments.push(self.attachment_for_ai(conversation, id)?.metadata);
        }
        Ok(attachments)
    }

    pub(crate) fn attach_user_message(
        &self,
        tx: &Connection,
        bot: &str,
        conversation: &str,
        user: &str,
        submission: &AttachmentSubmission,
    ) -> Result<(), String> {
        for (position, attachment_id) in submission.ids.iter().enumerate() {
            let adopted = tx.execute(
                "UPDATE attachments SET draft_id=NULL,source_message_id=?1 WHERE id=?2 AND bot_id=?3 AND draft_id=?4",
                params![user, attachment_id, bot, submission.draft_id],
            ).map_err(attachment_db_error)?;
            let origin = if adopted > 0 {
                user.to_owned()
            } else {
                self.attachment_for_ai(conversation, attachment_id)?
                    .source_message_id
            };
            tx.execute(
                "INSERT INTO message_attachments(message_id,attachment_id,position) VALUES(?,?,?)",
                params![user, attachment_id, position as i64],
            )
            .map_err(attachment_db_error)?;
            record_dependency(tx, user, attachment_id, &origin)?;
        }
        Ok(())
    }

    pub(crate) fn inherit_attachment_dependencies(
        &self,
        tx: &Connection,
        bot: &str,
        conversation: &str,
        user: &str,
        assistant: &str,
        sources: &[crate::context::Material],
    ) -> Result<bool, String> {
        let mut inherited = attachment_dependency_ids(tx, user)?;
        for source in sources.iter().filter(|source| source.kind == "message") {
            let found = attachment_dependency_ids(tx, &source.id)?;
            if !found.is_empty() && !self.attachment_sources_valid(conversation, &source.id)? {
                return Err(MISSING.into());
            }
            inherited.extend(found);
        }
        for (attachment, source) in &inherited {
            record_dependency(tx, assistant, attachment, source)?;
            link_attachment_origin(tx, bot, assistant, source)?;
        }
        if inherited.is_empty() {
            return Ok(false);
        }
        keep_local(tx, bot, user)?;
        keep_local(tx, bot, assistant)?;
        Ok(true)
    }

    pub(crate) fn conversation_has_attachment_sources(&self, conversation: &str) -> Result<bool, String> {
        self.conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM messages m WHERE m.conversation_id=?1 AND (
                    EXISTS(SELECT 1 FROM attachment_dependencies d WHERE d.message_id=m.id)
                    OR EXISTS(SELECT 1 FROM message_attachments a WHERE a.message_id=m.id)
                )
            )",
            [conversation],
            |row| row.get(0),
        ).map_err(attachment_db_error)
    }

    pub(crate) fn message_has_attachment_sources(&self, message: &str) -> Result<bool, String> {
        self.conn.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM attachment_dependencies WHERE message_id=?1)
                 OR EXISTS(SELECT 1 FROM message_attachments WHERE message_id=?1)",
        ).and_then(|mut statement| statement.query_row([message], |row| row.get(0)))
            .map_err(attachment_db_error)
    }

    pub(crate) fn attachment_sources_valid(
        &self,
        conversation: &str,
        message: &str,
    ) -> Result<bool, String> {
        let expected: u32 = self
            .conn
            .prepare_cached("SELECT count(*) FROM attachment_dependencies WHERE message_id=?")
            .and_then(|mut statement| statement.query_row([message], |row| row.get(0)))
            .map_err(attachment_db_error)?;
        if expected == 0 {
            return Ok(true);
        }
        Ok(self
            .authorized_attachments(conversation, None, Some(message), None)?
            .len()
            == expected as usize)
    }

    pub(crate) fn register_attachment_use(
        &self,
        conversation: &str,
        assistant: &str,
        native_session: Option<&str>,
        id: &str,
    ) -> Result<ScopedAttachment, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(attachment_db_error)?;
        let item = self.attachment_for_ai(conversation, id)?;
        Self::register_attachment_uses(
            &tx,
            conversation,
            assistant,
            native_session,
            std::slice::from_ref(&item),
        )?;
        tx.commit().map_err(attachment_db_error)?;
        Ok(item)
    }

    /// Bind the attachment lineage already approved at submission, including
    /// descriptions in the SDK prompt that never trigger a file read.
    pub(crate) fn bind_sdk_attachment_sources(
        &self,
        prepared: &crate::context::PreparedContext,
        session: &str,
    ) -> Result<(), String> {
        self.validate_context(prepared).map_err(|e| e.to_string())?;
        let message = prepared.submitted_assistant_id().ok_or("本轮消息尚未提交。")?;
        self.conn.execute(
            "INSERT INTO attachment_native_sources(session_id,conversation_id,attachment_id,source_message_id)
             SELECT ?1, ?2, attachment_id, source_message_id FROM attachment_dependencies WHERE message_id=?3
             ON CONFLICT(session_id,attachment_id) DO NOTHING",
            params![session, prepared.conversation, message],
        ).map_err(attachment_db_error)?;
        Ok(())
    }

    // Items have already been authorized under the same DB lock.
    pub(crate) fn register_attachment_batch_use(
        &self,
        conversation: &str,
        assistant: &str,
        native_session: Option<&str>,
        items: &[ScopedAttachment],
    ) -> Result<(), String> {
        if items.is_empty() {
            return Ok(());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(attachment_db_error)?;
        Self::register_attachment_uses(&tx, conversation, assistant, native_session, items)?;
        tx.commit().map_err(attachment_db_error)
    }

    fn register_attachment_uses(
        tx: &Connection,
        conversation: &str,
        assistant: &str,
        native_session: Option<&str>,
        items: &[ScopedAttachment],
    ) -> Result<(), String> {
        let (bot, user): (String, String) = tx.query_row(
            "SELECT c.bot_id,u.id FROM messages m JOIN conversations c ON c.id=m.conversation_id
             JOIN messages u ON u.conversation_id=m.conversation_id AND u.turn_id=m.turn_id AND u.role='user'
             WHERE m.id=? AND c.id=? AND m.role='assistant' AND m.status='streaming'",
            params![assistant, conversation], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(attachment_db_error)?.ok_or("本轮回复已经结束。")?;
        keep_local(tx, &bot, assistant)?;
        keep_local(tx, &bot, &user)?;
        for item in items {
            record_dependency(tx, assistant, &item.metadata.id, &item.source_message_id)?;
            link_attachment_origin(tx, &bot, assistant, &item.source_message_id)?;
            if let Some(session) = native_session {
                tx.execute("INSERT OR IGNORE INTO attachment_native_sources(session_id,conversation_id,attachment_id,source_message_id)
                            VALUES(?,?,?,?)", params![session, conversation, item.metadata.id, item.source_message_id])
                    .map_err(attachment_db_error)?;
            }
        }
        Ok(())
    }
}

fn attachment_dependency_ids(
    db: &Connection,
    message: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut statement = db.prepare(
        "SELECT attachment_id,source_message_id FROM attachment_dependencies WHERE message_id=?",
    ).map_err(attachment_db_error)?;
    let rows = statement
        .query_map([message], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(attachment_db_error)?;
    rows.collect::<rusqlite::Result<_>>()
        .map_err(attachment_db_error)
}

fn record_dependency(
    db: &Connection,
    message: &str,
    attachment: &str,
    source: &str,
) -> Result<(), String> {
    db.execute("INSERT OR IGNORE INTO attachment_dependencies(message_id,attachment_id,source_message_id) VALUES(?,?,?)",
        params![message, attachment, source]).map_err(attachment_db_error)?;
    Ok(())
}

fn link_attachment_origin(
    db: &Connection,
    bot: &str,
    assistant: &str,
    origin: &str,
) -> Result<(), String> {
    db.execute(
        "INSERT INTO message_context_links(bot_id,assistant_message_id,kind,source_ref,source_version)
         SELECT ?1,?2,'message',?3,coalesce((SELECT revision FROM message_ai_state WHERE message_id=?3),1)
         WHERE NOT EXISTS(SELECT 1 FROM message_context_links WHERE assistant_message_id=?2 AND kind='message' AND source_ref=?3)",
        params![bot, assistant, origin],
    ).map_err(attachment_db_error)?;
    Ok(())
}

fn keep_local(db: &Connection, bot: &str, message: &str) -> Result<(), String> {
    let updated = db
        .execute(
            "INSERT INTO message_ai_state(message_id,bot_id,evidence_allowed) VALUES(?,?,0)
         ON CONFLICT(message_id) DO UPDATE SET evidence_allowed=0 WHERE evidence_allowed<>0",
            params![message, bot],
        )
        .map_err(attachment_db_error)?;
    if updated > 0 {
        db.execute(
            "DELETE FROM memory_cognition_signals WHERE bot_id=? AND message_id=?",
            params![bot, message],
        )
        .map_err(attachment_db_error)?;
    }
    Ok(())
}

#[cfg(test)]
mod attachment_tests {
    use super::*;
    use crate::{claude, context::ContextAssembler};

    fn import(db: &Db, draft: &str, name: &str) -> Attachment {
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join(name);
        fs::write(&path, "合成附件内容。").unwrap();
        let staged = StagedAttachment::from_path(&db.attachment_storage().unwrap(), &path).unwrap();
        db.publish_attachment("hino", draft, staged).unwrap()
    }

    #[test]
    fn startup_reclaims_abandoned_copies_and_retains_visible_drafts() {
        let db = Db::memory().unwrap();
        let kept = import(&db, "kept", "保留.txt");
        let abandoned = import(&db, "abandoned", "废弃.txt");
        let young = import(&db, "young", "准备中.txt");
        for attachment in [&kept, &abandoned] {
            db.conn
                .execute(
                    "UPDATE attachments SET created_at=0 WHERE id=?",
                    [&attachment.id],
                )
                .unwrap();
        }
        let (_, abandoned_copy) = db
            .attachment_for_preview("hino", None, Some("abandoned"), &abandoned.id)
            .unwrap();
        db.reconcile_attachment_drafts(&[kept.id.clone()]).unwrap();
        assert!(!abandoned_copy.exists());
        assert!(db
            .attachment_for_preview("hino", None, Some("kept"), &kept.id)
            .is_ok());
        assert!(db
            .attachment_for_preview("hino", None, Some("young"), &young.id)
            .is_ok());
        let turn = db
            .attachment_lease_dir()
            .unwrap()
            .join("turn-recovery-fixture");
        fs::create_dir(&turn).unwrap();
        let file = turn.join("stale.txt");
        fs::write(&file, "fixture").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        db.recover_attachment_leases(Duration::ZERO);
        assert!(!turn.exists());
    }

    fn commit(
        db: &Db,
        conversation: &str,
        text: &str,
        submission: AttachmentSubmission,
    ) -> Result<(String, String, String), String> {
        let input = db.context_input(conversation, claude::MODEL, text).unwrap();
        let prepared = ContextAssembler::assemble_submission(input, None, submission).unwrap();
        db.commit_submission(&prepared, "fixture")
    }

    fn draft_attachment(attachment: &Attachment) -> AttachmentSubmission {
        AttachmentSubmission {
            ids: vec![attachment.id.clone()],
            draft_id: Some("draft".into()),
            ..Default::default()
        }
    }

    #[test]
    fn attachment_only_submission_is_atomic_and_titles_conversation() {
        let database = Db::memory().unwrap();
        let conversation = database.new_conversation(None).unwrap().id;
        let file = import(&database, "draft", "设计说明.txt");
        let other_draft = import(&database, "other", "wrong-draft.txt");
        let mut submit = draft_attachment(&file);
        submit.ids.push(other_draft.id.clone());
        assert!(commit(&database, &conversation, "", submit).is_err());
        assert!(database.messages(&conversation, None).unwrap().is_empty());
        assert!(database
            .attachment_for_preview("hino", None, Some("draft"), &file.id)
            .is_ok());

        let durable_user_id = id();
        let mut submit = draft_attachment(&file);
        submit.submission_id = Some(durable_user_id.clone());
        let (_, _, user) = commit(&database, &conversation, "", submit).unwrap();
        assert_eq!(user, durable_user_id);
        let rows = database.messages(&conversation, None).unwrap();
        assert_eq!(rows[0].attachments[0].name, "设计说明.txt");
        assert_eq!(rows[0].content, "");
        assert_eq!(database.conversations().unwrap()[0].title, "设计说明.txt");
        database
            .discard_draft_attachment("hino", "draft", &file.id)
            .unwrap();
        assert!(database.attachment_for_ai(&conversation, &file.id).is_ok());
    }

    #[test]
    fn retry_uses_the_original_messages_and_attachment_references() {
        let database = Db::memory().unwrap();
        let conversation = database.new_conversation(None).unwrap().id;
        let file = import(&database, "draft", "notes.md");
        let initial = commit(&database, &conversation, "", draft_attachment(&file)).unwrap();
        database
            .finish(&initial.0, "partial", "error", Some("network"))
            .unwrap();
        let loaded = database.load_retry_turn(&conversation, &initial.2).unwrap();
        assert_eq!(loaded.attachment_ids, [file.id.clone()]);
        let retried = commit(
            &database,
            &conversation,
            "",
            AttachmentSubmission {
                ids: loaded.attachment_ids,
                retry_user_id: Some(initial.2.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(retried, initial);
        let rows = database.messages(&conversation, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].status, "streaming");
        assert_eq!(rows[1].content, "");
        assert!(rows[1].error.is_none());
    }

    #[test]
    fn same_conversation_references_keep_original_ownership_and_delete_copies() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.sqlite");
        let database = Db::open(&path).unwrap();
        let conversation = database.new_conversation(None).unwrap().id;
        let other = database.new_conversation(None).unwrap().id;
        let file = import(&database, "draft", "report.txt");
        let (_, _, user) =
            commit(&database, &conversation, "原始", draft_attachment(&file)).unwrap();
        let reference = AttachmentSubmission {
            ids: vec![file.id.clone()],
            ..Default::default()
        };
        assert!(commit(&database, &other, "别处引用", reference.clone()).is_err());
        let (reply, _, referenced_by) =
            commit(&database, &conversation, "同会话引用", reference).unwrap();
        let scoped = database.attachment_for_ai(&conversation, &file.id).unwrap();
        assert_eq!(scoped.source_message_id, user);
        assert_ne!(referenced_by, user);
        let managed_path = scoped.path;
        drop(database);

        let database = Db::open(&path).unwrap();
        assert!(database
            .attachment_sources_valid(&conversation, &reply)
            .unwrap());
        assert!(managed_path.is_file());
        database
            .conn
            .execute("DELETE FROM messages WHERE id=?", [&user])
            .unwrap();
        assert!(!database
            .attachment_sources_valid(&conversation, &reply)
            .unwrap());
        drop(database);
        let database = Db::open(&path).unwrap();
        assert!(!managed_path.exists());
        assert!(database
            .attachment_catalog(&conversation)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn attachment_sources_stay_out_of_baishou_and_require_history_consent() {
        let db = Db::memory().unwrap();
        let model = db.save_agent_model(crate::models::AgentModelInput {
            profile: Default::default(),
            id: None,
            name: "附件记忆合并测试".into(),
            provider: "custom".into(),
            base_url: "http://127.0.0.1:3425".into(),
            model_id: "claude-sonnet-4-6".into(),
            api_key: Some("fixture-key".into()),
        }).unwrap();
        db.activate_agent_model(&model.id).unwrap();
        let conversation = db.new_conversation(None).unwrap().id;

        let (ordinary, _, _) = commit(&db, &conversation, "平常对话", Default::default()).unwrap();
        db.finish(&ordinary, "普通答复", "complete", None).unwrap();
        let file = import(&db, "draft", "private.txt");
        let (attachment_reply, _, _) = commit(
            &db, &conversation, "附件提问", draft_attachment(&file),
        ).unwrap();
        db.finish(&attachment_reply, "附件派生答复", "complete", None).unwrap();

        let prepare = || db.prepare_remote_chat(&conversation, claude::MODEL, "继续", None).unwrap();
        let ungranted = prepare();
        assert!(!ungranted.allows_remote_history());
        assert!(ungranted.messages().iter().any(|m| m.content == "普通答复"));
        assert!(!ungranted.messages().iter().any(|m| m.content == "附件派生答复"));

        let grant = db.memory_chat_authorization("hino", claude::MODEL).unwrap();
        db.set_memory_chat_authorization("hino", claude::MODEL, Some(&grant.confirmation)).unwrap();
        let granted = prepare();
        assert!(granted.messages().iter().any(|m| m.content == "附件派生答复"));
        let (followup, _) = db.commit_context(&granted, "fixture").unwrap();
        db.finish(&followup, "继承了附件的答复", "complete", None).unwrap();

        assert!(db.baishou_pending_text("hino", &conversation, &ordinary).unwrap().is_some());
        for message in [&attachment_reply, &followup] {
            assert!(!db.baishou_source_allowed("hino", &conversation, Some(message)).unwrap());
            assert!(db.baishou_pending_text("hino", &conversation, message).unwrap().is_none());
        }

        db.set_memory_chat_authorization("hino", claude::MODEL, None).unwrap();
        assert!(db.validate_context(&granted).is_err());
        let revoked = prepare();
        assert!(revoked.messages().iter().any(|m| m.content == "普通答复"));
        for hidden in ["附件派生答复", "继承了附件的答复"] {
            assert!(!revoked.messages().iter().any(|m| m.content == hidden));
        }
    }

    #[test]
    fn tool_read_and_subsequent_context_preserve_revocable_source_lineage() {
        let database = Db::memory().unwrap();
        let conversation = database.new_conversation(None).unwrap().id;
        let file = import(&database, "draft", "private.txt");
        let (first, _, user) =
            commit(&database, &conversation, "", draft_attachment(&file)).unwrap();
        database.finish(&first, "原答复", "complete", None).unwrap();
        let (reply, _, question) =
            commit(&database, &conversation, "请再看一次", Default::default()).unwrap();
        database
            .register_attachment_use(&conversation, &reply, None, &file.id)
            .unwrap();
        database
            .finish(&reply, "附件派生答复", "complete", None)
            .unwrap();
        let (inherited, _, _) =
            commit(&database, &conversation, "下一轮", Default::default()).unwrap();
        assert!(database
            .attachment_sources_valid(&conversation, &inherited)
            .unwrap());
        let disallowed: i64 = database.conn.query_row(
            "SELECT count(*) FROM message_ai_state WHERE message_id IN (?1,?2,?3) AND evidence_allowed=0",
            params![question, reply, inherited], |row| row.get(0),
        ).unwrap();
        assert_eq!(disallowed, 3);
        database
            .conn
            .execute(
                "UPDATE message_ai_state SET ai_allowed=0 WHERE message_id=?",
                [user],
            )
            .unwrap();
        assert!(!database
            .attachment_sources_valid(&conversation, &inherited)
            .unwrap());
        assert!(database.attachment_for_ai(&conversation, &file.id).is_err());
        let input = database
            .context_input(&conversation, claude::MODEL, "重建")
            .unwrap();
        assert!(!input
            .turns
            .iter()
            .flatten()
            .any(|source| source.id == reply));
    }
}
