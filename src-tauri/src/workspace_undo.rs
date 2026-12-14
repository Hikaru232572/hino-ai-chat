use crate::{artifacts::ensure_within, db::Db, models::now};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata, Permissions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::process::Command;

const FILE_LIMIT: usize = 16 * 1024 * 1024;
const RUN_LIMIT: usize = 64 * 1024 * 1024;
const FILE_TOO_LARGE: &str = "文件超过 16 MiB 快照上限。";
const RUN_TOO_LARGE: &str = "本轮已达 64 MiB 快照上限。";
const OVERLAPPING_RUNS: &str = "本轮与另一个任务同时操作相同工作区，无法单独验证文件改动。";
const UNSUPPORTED_PATH: &str = "符号链接、重解析点和非普通文件不支持自动恢复。";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoMode {
    Git,
    Snapshot,
}

impl UndoMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Snapshot => "snapshot",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoStatus {
    Recording,
    Ready,
    Reverted,
    Conflict,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoFileEntry {
    pub rel_path: String,
    pub change_kind: String,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    pub pre_snapshot_file: Option<String>,
    #[serde(default)]
    pub post_snapshot_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_snapshot_note: Option<String>,
    #[serde(default)]
    pub reverted: bool,
    pub revertable: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceUndoSummary {
    pub mode: UndoMode,
    pub scope_note: String,
    pub files: Vec<UndoFileEntry>,
    pub omitted_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<RevertConflict>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceUndoRecord {
    pub id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub workspace_root: String,
    pub mode: UndoMode,
    pub git_head: Option<String>,
    pub status: UndoStatus,
    pub summary: WorkspaceUndoSummary,
    pub reverted_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertConflict {
    pub rel_path: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertOutcome {
    pub status: UndoStatus,
    pub reverted_files: Vec<String>,
    pub conflicts: Vec<RevertConflict>,
}

#[derive(Debug)]
enum DiskState {
    Missing,
    File {
        hash: String,
        bytes: u64,
        permissions: Permissions,
    },
    Unsupported(String),
}

impl DiskState {
    fn hash(&self) -> Option<&str> {
        match self {
            Self::File { hash, .. } => Some(hash),
            _ => None,
        }
    }

    fn same_bytes(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Missing, Self::Missing) => true,
            (Self::Unsupported(a), Self::Unsupported(b)) => a == b,
            (Self::File { hash: a, .. }, Self::File { hash: b, .. }) => a == b,
            _ => false,
        }
    }

    fn matches(&self, expected: Option<&str>) -> bool {
        match self {
            Self::File { hash, .. } => Some(hash.as_str()) == expected,
            Self::Missing => expected.is_none(),
            Self::Unsupported(_) => false,
        }
    }
}

struct Baseline {
    disk: DiskState,
    snapshot: Option<String>,
    note: Option<String>,
}

struct GitBaseline {
    root: PathBuf,
    head: Option<String>,
    ignored: BTreeSet<PathBuf>,
}

pub struct WorkspaceUndoSession {
    root: PathBuf,
    storage: PathBuf,
    run_id: String,
    git: Option<GitBaseline>,
    before: BTreeMap<String, Baseline>,
    stored_bytes: usize,
}

fn related_paths(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn file_error(path: &Path, error: io::Error) -> String {
    format!("{}：{error}", path.display())
}

fn strict_relative(path: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for part in path.components() {
        let part = match part {
            Component::Normal(part) => part,
            Component::CurDir => continue,
            _ => return Err("目标路径必须位于工作区内。".into()),
        };
        let part = part.to_str().ok_or("撤销不支持非 UTF-8 路径。")?;
        if part.contains([':', '\\', '\0']) {
            return Err(format!("撤销不支持此路径：{}", path.display()));
        }
        #[cfg(windows)]
        if part.ends_with([' ', '.']) {
            return Err(format!("撤销不支持此路径：{}", path.display()));
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err("撤销目标必须是工作区内的文件。".into());
    }
    Ok(parts.join("/"))
}

fn reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn check_root(root: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(root).map_err(|e| file_error(root, e))?;
    if !metadata.is_dir() || reparse(&metadata) || ensure_within(root, root)? != root {
        return Err("工作区或快照的根目录已变化。".into());
    }
    Ok(())
}

#[cfg(windows)]
fn windows_path_segment_eq(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CompareStringOrdinal(
            left: *const u16,
            left_len: i32,
            right: *const u16,
            right_len: i32,
            ignore_case: i32,
        ) -> i32;
    }

    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    let left: Vec<_> = left.encode_wide().collect();
    let right: Vec<_> = right.encode_wide().collect();
    let (Ok(left_len), Ok(right_len)) = (i32::try_from(left.len()), i32::try_from(right.len()))
    else {
        return false;
    };
    const CSTR_EQUAL: i32 = 2;
    // Both UTF-16 buffers remain valid for the specified lengths.
    (unsafe { CompareStringOrdinal(left.as_ptr(), left_len, right.as_ptr(), right_len, 1) })
        == CSTR_EQUAL
}

#[cfg(windows)]
fn strip_workspace_prefix<'a>(path: &'a Path, root: &Path) -> Result<Option<&'a Path>, String> {
    use std::path::Prefix::{Disk, VerbatimDisk, VerbatimUNC, UNC};

    if let Ok(relative) = path.strip_prefix(root) {
        return Ok(Some(relative));
    }

    let mut parts = path.components();
    for expected in root.components() {
        let Some(actual) = parts.next() else {
            return Ok(None);
        };
        let matches = match (actual, expected) {
            (Component::Normal(a), Component::Normal(b)) => windows_path_segment_eq(a, b),
            (Component::Prefix(a), Component::Prefix(b)) => match (a.kind(), b.kind()) {
                (Disk(a) | VerbatimDisk(a), Disk(b) | VerbatimDisk(b)) => {
                    a.eq_ignore_ascii_case(&b)
                }
                (UNC(a, b) | VerbatimUNC(a, b), UNC(c, d) | VerbatimUNC(c, d)) => {
                    windows_path_segment_eq(a, c) && windows_path_segment_eq(b, d)
                }
                _ => a == b,
            },
            _ => actual == expected,
        };
        if !matches {
            return Ok(None);
        }
    }

    // A case-sensitive directory can contain a separate root with this spelling.
    let requested_root = path
        .ancestors()
        .nth(parts.clone().count())
        .ok_or("无法定位目标路径的工作区根目录。")?;
    let metadata =
        fs::symlink_metadata(requested_root).map_err(|e| file_error(requested_root, e))?;
    if !metadata.is_dir() || reparse(&metadata) {
        return Err(format!("{}：{UNSUPPORTED_PATH}", requested_root.display()));
    }
    if ensure_within(root, requested_root)? != root {
        return Ok(None);
    }
    Ok(Some(parts.as_path()))
}

// Check each ancestor before accessing the leaf. Missing paths are checked
// against their nearest existing parent.
fn checked_target(root: &Path, rel: &str) -> Result<(PathBuf, Option<Metadata>), String> {
    check_root(root)?;
    let relative = Path::new(rel);
    strict_relative(relative)?;
    let mut current = root.to_path_buf();
    let mut parts = relative.components();
    while let Some(part) = parts.next() {
        current.push(part);
        let tail = parts.as_path();
        match fs::symlink_metadata(&current) {
            Ok(metadata)
                if reparse(&metadata) || (!metadata.is_dir() && !tail.as_os_str().is_empty()) =>
            {
                return Err(format!("{}：{UNSUPPORTED_PATH}", current.display()));
            }
            Ok(metadata) => {
                current = ensure_within(root, &current)?;
                if tail.as_os_str().is_empty() {
                    return Ok((current, Some(metadata)));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                current.extend(parts);
                return Ok((current, None));
            }
            Err(e) => return Err(file_error(&current, e)),
        }
    }
    Err("撤销目标路径为空。".into())
}

fn hash_reader(mut reader: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            return Ok(format!("{:x}", digest.finalize()));
        }
        digest.update(&buffer[..size]);
    }
}

fn hash_bytes(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn disk_state(root: &Path, rel: &str) -> Result<DiskState, String> {
    strict_relative(Path::new(rel))?;
    check_root(root)?;
    let target = root.join(rel);
    // Git lists symlinks at their leaf path. Fingerprint the link itself
    // without resolving it, so replacement by or of a link is reported.
    let parent = Path::new(rel)
        .parent()
        .filter(|path| !path.as_os_str().is_empty());
    if let Some(parent) = parent {
        let (_, metadata) = checked_target(root, &strict_relative(parent)?)?;
        match metadata {
            None => return Ok(DiskState::Missing),
            Some(metadata) if !metadata.is_dir() => {
                return Ok(DiskState::Unsupported("parent".into()))
            }
            Some(_) => {}
        }
    }
    match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.file_type().is_symlink() => fs::read_link(&target)
            .map(|link| DiskState::Unsupported(format!("link:{link:?}")))
            .map_err(|e| file_error(&target, e)),
        Ok(metadata) if reparse(&metadata) || !metadata.is_file() => Ok(DiskState::Unsupported(
            format!("type:{:?}", metadata.file_type()),
        )),
        Ok(metadata) => {
            let (path, _) = checked_target(root, rel)?;
            let hash = File::open(&path)
                .and_then(hash_reader)
                .map_err(|e| file_error(&path, e))?;
            Ok(DiskState::File {
                hash,
                bytes: metadata.len(),
                permissions: metadata.permissions(),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(DiskState::Missing),
        Err(e) => Err(file_error(&target, e)),
    }
}

async fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("git");
    command
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    tokio::time::timeout(Duration::from_secs(20), command.output())
        .await
        .map_err(|_| format!("Git {} 超时。", args.join(" ")))?
        .map_err(|e| format!("无法执行 Git {}：{e}", args.join(" ")))
}

fn git_failure(output: &Output) -> String {
    format!(
        "Git {}：{}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

async fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = git(root, args).await?;
    if !output.status.success() {
        return Err(git_failure(&output));
    }
    Ok(output.stdout)
}

async fn discover_git(workspace: &Path) -> Result<Option<GitBaseline>, String> {
    let output = git(workspace, &["rev-parse", "--show-toplevel"]).await?;
    if !output.status.success() {
        if output.stderr.starts_with(b"fatal: not a git repository") {
            return Ok(None);
        }
        return Err(git_failure(&output));
    }
    let root = String::from_utf8_lossy(&output.stdout);
    let root = dunce::canonicalize(root.trim_end_matches(['\r', '\n']))
        .map_err(|e| format!("无法访问 Git 工作区根目录：{e}"))?;
    ensure_within(&root, workspace)?;
    let output = git(workspace, &["rev-parse", "--verify", "HEAD"]).await?;
    let head = if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        // The symbolic branch exists but has no ref in a newly initialized repo.
        let reference = git_bytes(workspace, &["symbolic-ref", "HEAD"]).await?;
        let reference = String::from_utf8_lossy(&reference);
        let exists = git(
            workspace,
            &["show-ref", "--verify", "--quiet", reference.trim()],
        )
        .await?;
        if exists.status.code() != Some(1) || !exists.stderr.is_empty() {
            return Err(git_failure(&output));
        }
        None
    };
    Ok(Some(GitBaseline {
        root,
        head,
        ignored: BTreeSet::new(),
    }))
}

fn git_local_path<'a>(bytes: &'a [u8], prefix: &Path) -> Result<&'a Path, String> {
    let path = std::str::from_utf8(bytes).map_err(|e| format!("无法解码 Git 文件路径：{e}"))?;
    Path::new(path)
        .strip_prefix(prefix)
        .map_err(|e| format!("{path}：{e}"))
}

async fn git_ignored(workspace: &Path, repo: &Path) -> Result<BTreeSet<PathBuf>, String> {
    // An ignored directory is represented by its prefix. If a task makes
    // those files visible to Git, their prior bytes are unknown, not absent.
    let listed = git_bytes(
        workspace,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "--full-name",
            "-z",
            "--",
            ".",
        ],
    )
    .await?;
    let prefix = workspace.strip_prefix(repo).map_err(|e| e.to_string())?;
    listed
        .split(|b| *b == 0)
        .filter(|path| !path.is_empty())
        .map(|path| git_local_path(path, prefix).map(Path::to_path_buf))
        .collect()
}

async fn git_paths(
    workspace: &Path,
    repo: &Path,
) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let status = git_bytes(
        workspace,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--",
            ".",
        ],
    )
    .await?;
    let listed = git_bytes(
        workspace,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--full-name",
            "-z",
            "--",
            ".",
        ],
    )
    .await?;
    let prefix = workspace.strip_prefix(repo).map_err(|e| e.to_string())?;
    let decode = |path: &[u8]| strict_relative(git_local_path(path, prefix)?);
    let mut dirty = BTreeSet::new();
    for raw in status.split(|b| *b == 0).filter(|line| !line.is_empty()) {
        let path = raw.get(3..).ok_or("Git 返回无效的 porcelain 记录。")?;
        dirty.insert(decode(path)?);
    }
    let mut all = dirty.clone();
    for raw in listed.split(|b| *b == 0).filter(|line| !line.is_empty()) {
        all.insert(decode(raw)?);
    }
    Ok((all, dirty))
}

fn snapshot_data(root: &Path, rel: &str, limit: usize) -> Result<Vec<u8>, String> {
    let (path, metadata) = checked_target(root, rel)?;
    if !metadata.is_some_and(|m| m.is_file()) {
        return Err(format!("{rel}：快照目标不是普通文件。"));
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| file_error(&path, e))?;
    if bytes.len() > limit {
        return Err(format!("{rel}：{FILE_TOO_LARGE}"));
    }
    Ok(bytes)
}

fn set_permissions(file: &File, permissions: &Permissions) -> io::Result<()> {
    #[cfg(unix)]
    file.set_permissions(permissions.clone())?;
    #[cfg(not(unix))]
    let _unused = (file, permissions);
    Ok(())
}

impl WorkspaceUndoSession {
    pub async fn begin_run(workspace: &Path, storage: &Path, run_id: &str) -> Result<Self, String> {
        let root = dunce::canonicalize(workspace).map_err(|e| file_error(workspace, e))?;
        let storage = dunce::canonicalize(storage).map_err(|e| file_error(storage, e))?;
        if related_paths(&storage, &root) {
            return Err("快照存储目录与工作区重叠。".into());
        }
        if strict_relative(Path::new(run_id))?.contains('/') {
            return Err("无效的撤销任务 ID。".into());
        }
        // Only use Git mode when the discovered repository does not also contain
        // the undo snapshot directory (e.g. dev profiles under .local/ or an
        // ancestor dotfiles .git in the user's home directory). Because
        // related_paths above already guarantees `storage` and `root` are
        // disjoint, falling back to Snapshot mode keeps undo safely scoped to `root`.
        let git = discover_git(&root)
            .await?
            .filter(|baseline| !storage.starts_with(&baseline.root));
        Ok(Self {
            root,
            storage,
            run_id: run_id.into(),
            git,
            before: BTreeMap::new(),
            stored_bytes: 0,
        })
    }

    pub(crate) fn workspace_root(&self) -> &Path {
        &self.root
    }

    pub fn mode(&self) -> UndoMode {
        if self.git.is_some() {
            UndoMode::Git
        } else {
            UndoMode::Snapshot
        }
    }

    fn summary(&self) -> WorkspaceUndoSummary {
        let mode = self.mode();
        let scope_note = match mode {
            UndoMode::Git => "追踪工作区中 Git 可见的文件改动，包括 Shell 和脚本。",
            UndoMode::Snapshot => "仅自动快照 Write/Edit 类文件改动，不含 Shell。",
        };
        WorkspaceUndoSummary {
            mode,
            scope_note: scope_note.into(),
            files: Vec::new(),
            omitted_count: 0,
            conflicts: Vec::new(),
        }
    }

    pub fn register(&self, db: &Db, conversation_id: &str) -> Result<(), String> {
        let tx = db.conn.unchecked_transaction().map_err(db_error)?;
        let mut active = tx.prepare(
            "SELECT run_id,workspace_root,summary_json FROM workspace_undo_records WHERE status='recording'",
        ).map_err(db_error)?;
        let overlapping: Vec<_> = active
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(db_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_error)?;
        drop(active);
        let overlap = || RevertConflict {
            rel_path: String::new(),
            reason: OVERLAPPING_RUNS.into(),
        };
        let mut summary = self.summary();
        for (run, root, data) in overlapping {
            if !related_paths(Path::new(&root), &self.root) {
                continue;
            }
            let mut other: WorkspaceUndoSummary = column_json(&data, 2).map_err(db_error)?;
            if other.conflicts.is_empty() {
                other.conflicts.push(overlap());
                tx.execute(
                    "UPDATE workspace_undo_records SET summary_json=?,updated_at=? WHERE run_id=?",
                    params![json(&other)?, now(), run],
                )
                .map_err(db_error)?;
            }
            if summary.conflicts.is_empty() {
                summary.conflicts.push(overlap());
            }
        }
        tx.execute(
            "INSERT INTO workspace_undo_records \
             (id,run_id,conversation_id,workspace_root,mode,git_head,status,summary_json,created_at,updated_at) \
             VALUES (?1,?1,?2,?3,?4,?5,'recording',?6,?7,?7)",
            params![self.run_id, conversation_id, self.root.to_str().ok_or("工作区根目录不是 UTF-8。")?,
                self.mode().as_str(), self.git.as_ref().and_then(|g| g.head.as_deref()), json(&summary)?, now()],
        ).map_err(db_error)?;
        tx.commit().map_err(db_error)
    }

    pub async fn capture_baseline(&mut self) -> Result<(), String> {
        let Some(git) = &mut self.git else {
            return Ok(());
        };
        let (paths, dirty) = git_paths(&self.root, &git.root).await?;
        git.ignored = git_ignored(&self.root, &git.root).await?;
        for rel in paths {
            self.capture(&rel, dirty.contains(&rel))?;
        }
        Ok(())
    }

    pub fn capture_pre_write(&mut self, path: &str) -> Result<(), String> {
        #[cfg(not(windows))]
        let normalized = path.replace('\\', "/");
        #[cfg(not(windows))]
        let path = normalized.as_str();

        let path = Path::new(path);
        if path.components().any(|c| c == Component::ParentDir) {
            return Ok(());
        }
        let relative = if path.is_absolute() {
            #[cfg(windows)]
            let relative = strip_workspace_prefix(path, &self.root)?;
            #[cfg(not(windows))]
            let relative = path.strip_prefix(&self.root).ok();

            let Some(relative) = relative else {
                return Ok(());
            };
            relative
        } else {
            if path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_))) {
                return Ok(());
            }
            path
        };
        let rel = strict_relative(relative)?;
        let (target, _) = checked_target(&self.root, &rel)?;
        let rel = strict_relative(target.strip_prefix(&self.root).map_err(|e| e.to_string())?)?;
        self.capture(&rel, true)
    }

    fn capture(&mut self, rel: &str, copy: bool) -> Result<(), String> {
        if self.before.contains_key(rel) {
            return Ok(());
        }
        let disk = disk_state(&self.root, rel)?;
        let mut baseline = Baseline {
            disk,
            snapshot: None,
            note: None,
        };
        if copy {
            if let DiskState::File {
                hash,
                bytes,
                permissions,
            } = &baseline.disk
            {
                if let Some(note) = self.limit_note(*bytes) {
                    baseline.note = Some(note.into());
                } else {
                    let data = snapshot_data(&self.root, rel, FILE_LIMIT)?;
                    if hash_bytes(&data) != *hash {
                        return Err(format!("{rel}：文件在创建快照期间发生变化。"));
                    }
                    baseline.snapshot = Some(self.store_snapshot("pre", &data, permissions)?);
                }
            }
        }
        self.before.insert(rel.into(), baseline);
        Ok(())
    }

    fn limit_note(&self, bytes: u64) -> Option<&'static str> {
        if bytes > FILE_LIMIT as u64 {
            Some(FILE_TOO_LARGE)
        } else if bytes + self.stored_bytes as u64 > RUN_LIMIT as u64 {
            Some(RUN_TOO_LARGE)
        } else {
            None
        }
    }

    fn store_snapshot(
        &mut self,
        side: &str,
        data: &[u8],
        permissions: &Permissions,
    ) -> Result<String, String> {
        let name = crate::models::id();
        let rel = format!("{}/{side}/{name}", self.run_id);
        let (path, _) = checked_target(&self.storage, &rel)?;
        let parent = path.parent().ok_or("快照目录路径无效。")?;
        fs::create_dir_all(parent).map_err(|e| file_error(parent, e))?;
        let (path, _) = checked_target(&self.storage, &rel)?;
        let mut snapshot = File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| file_error(&path, e))?;
        snapshot
            .write_all(data)
            .and_then(|_| set_permissions(&snapshot, permissions))
            .and_then(|_| snapshot.sync_all())
            .map_err(|e| file_error(&path, e))?;
        self.stored_bytes += data.len();
        Ok(name)
    }

    async fn clean_blob(&self, rel: &str, expected: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(git) = &self.git else {
            return Ok(None);
        };
        let Some(head) = &git.head else {
            return Ok(None);
        };
        let repo_rel = strict_relative(
            self.root
                .strip_prefix(&git.root)
                .map_err(|e| e.to_string())?
                .join(rel)
                .as_path(),
        )?;
        let spec = format!("{head}:{repo_rel}");
        let size = git_bytes(&git.root, &["cat-file", "-s", &spec]).await?;
        let size: usize = String::from_utf8_lossy(&size)
            .trim()
            .parse::<usize>()
            .map_err(|e| e.to_string())?;
        if size > FILE_LIMIT {
            return Ok(None);
        }
        let data = git_bytes(&git.root, &["cat-file", "blob", &spec]).await?;
        if hash_bytes(&data) == expected {
            return Ok(Some(data));
        }
        // Compare the reconstructed Windows checkout against the actual
        // baseline hash. Never run external working-tree filters.
        let mut crlf = Vec::with_capacity(data.len());
        for (index, byte) in data.iter().copied().enumerate() {
            if byte == b'\n' && (index == 0 || data[index - 1] != b'\r') {
                crlf.push(b'\r');
            }
            crlf.push(byte);
        }
        Ok((crlf.len() <= FILE_LIMIT && hash_bytes(&crlf) == expected).then_some(crlf))
    }

    pub async fn finalize_run(&mut self) -> Result<WorkspaceUndoSummary, String> {
        let mut summary = self.summary();
        let mut paths: BTreeSet<String> = self.before.keys().cloned().collect();
        if let Some(git) = &self.git {
            let (after, _) = git_paths(&self.root, &git.root).await?;
            paths.extend(after);
        }
        for rel in paths {
            let after = disk_state(&self.root, &rel)?;
            let before = self.before.remove(&rel).unwrap_or_else(|| {
                let ignored = self.git.as_ref().is_some_and(|git| {
                    Path::new(&rel)
                        .ancestors()
                        .any(|path| git.ignored.contains(path))
                });
                let (disk, note) = if ignored {
                    let reason = "任务开始时 Git 忽略了此路径，无法验证原始内容。";
                    (DiskState::Unsupported(reason.into()), Some(reason.into()))
                } else {
                    (DiskState::Missing, None)
                };
                Baseline {
                    disk,
                    snapshot: None,
                    note,
                }
            });
            if before.disk.same_bytes(&after) {
                if let Some(snapshot) = &before.snapshot {
                    let rel = format!("{}/pre/{snapshot}", self.run_id);
                    let (path, _) = checked_target(&self.storage, &rel)?;
                    fs::remove_file(&path).map_err(|e| file_error(&path, e))?;
                    if let DiskState::File { bytes, .. } = &before.disk {
                        self.stored_bytes -= *bytes as usize;
                    }
                }
                continue;
            }
            let change_kind = if matches!(before.disk, DiskState::Missing) {
                "created"
            } else if matches!(after, DiskState::Missing) {
                "deleted"
            } else {
                "modified"
            };
            let mut snapshot = before.snapshot;
            let mut note = before.note;
            if note.is_none()
                && (matches!(before.disk, DiskState::Unsupported(_))
                    || matches!(after, DiskState::Unsupported(_)))
            {
                note = Some(UNSUPPORTED_PATH.into());
            }
            if note.is_none() && snapshot.is_none() {
                if let DiskState::File {
                    hash,
                    bytes,
                    permissions,
                } = &before.disk
                {
                    if let Some(reason) = self.limit_note(*bytes) {
                        note = Some(reason.into());
                    } else if let Some(data) = self.clean_blob(&rel, hash).await? {
                        snapshot = Some(self.store_snapshot("pre", &data, permissions)?);
                    } else {
                        note = Some("Git 对象无法重建任务开始前的文件字节。".into());
                    }
                }
            }
            summary.omitted_count += usize::from(note.is_some());
            summary.files.push(UndoFileEntry {
                rel_path: rel,
                change_kind: change_kind.into(),
                before_hash: before.disk.hash().map(str::to_owned),
                after_hash: after.hash().map(str::to_owned),
                pre_snapshot_file: snapshot,
                post_snapshot_file: None,
                post_snapshot_note: None,
                reverted: false,
                revertable: note.is_none(),
                note,
            });
        }
        // Preserve the existing restoration budget for all pre-images before
        // spending any remaining capacity on historical comparison.
        for file in summary
            .files
            .iter_mut()
            .filter(|file| file.revertable && file.after_hash.is_some())
        {
            let expected = file
                .after_hash
                .as_deref()
                .ok_or("变更记录缺少变更后的哈希。")?;
            let DiskState::File {
                hash,
                bytes,
                permissions,
            } = disk_state(&self.root, &file.rel_path)?
            else {
                return Err(format!("{}：创建变更后快照前文件已变化。", file.rel_path));
            };
            if hash != expected {
                return Err(format!("{}：创建变更后快照前文件已变化。", file.rel_path));
            }
            if let Some(note) = self.limit_note(bytes) {
                file.post_snapshot_note = Some(note.into());
                continue;
            }
            let data = snapshot_data(&self.root, &file.rel_path, FILE_LIMIT)?;
            if hash_bytes(&data) != expected {
                return Err(format!("{}：创建变更后快照期间文件已变化。", file.rel_path));
            }
            file.post_snapshot_file = Some(self.store_snapshot("post", &data, &permissions)?);
        }
        Ok(summary)
    }

    pub fn publish(
        &self,
        db: &Db,
        result: Result<WorkspaceUndoSummary, String>,
    ) -> Result<(), String> {
        match result {
            Ok(summary) if summary.files.is_empty() => {
                let (dir, metadata) = checked_target(&self.storage, &self.run_id)?;
                if metadata.is_some() {
                    fs::remove_dir_all(&dir).map_err(|e| file_error(&dir, e))?;
                }
                db.conn
                    .execute(
                        "DELETE FROM workspace_undo_records WHERE run_id=? AND status='recording'",
                        [&self.run_id],
                    )
                    .map_err(db_error)?;
                Ok(())
            }
            Ok(mut summary) => {
                let json: String = db.conn.query_row(
                    "SELECT summary_json FROM workspace_undo_records WHERE run_id=? AND status='recording'",
                    [&self.run_id], |row| row.get(0),
                ).map_err(db_error)?;
                summary.conflicts = column_json::<WorkspaceUndoSummary>(&json, 0)
                    .map_err(db_error)?
                    .conflicts;
                let status = if summary.conflicts.is_empty() {
                    "ready"
                } else {
                    "unavailable"
                };
                db.set_undo_status(&self.run_id, "recording", status, &summary)
            }
            Err(error) => {
                let mut summary = self.summary();
                summary.conflicts.push(RevertConflict {
                    rel_path: String::new(),
                    reason: error.clone(),
                });
                db.set_undo_status(&self.run_id, "recording", "unavailable", &summary)?;
                Err(error)
            }
        }
    }
}

fn db_error(error: rusqlite::Error) -> String {
    format!("工作区撤销数据库：{error}")
}

fn json<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn column_json<T: serde::de::DeserializeOwned>(value: &str, column: usize) -> rusqlite::Result<T> {
    serde_json::from_str(value).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn read_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceUndoRecord> {
    Ok(WorkspaceUndoRecord {
        id: row.get(0)?,
        run_id: row.get(1)?,
        conversation_id: row.get(2)?,
        workspace_root: row.get(3)?,
        mode: column_json(&format!(r#""{}""#, row.get::<_, String>(4)?), 4)?,
        git_head: row.get(5)?,
        status: column_json(&format!(r#""{}""#, row.get::<_, String>(6)?), 6)?,
        summary: column_json(&row.get::<_, String>(7)?, 7)?,
        reverted_at: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

const RECORD_COLUMNS: &str =
    "id,run_id,conversation_id,workspace_root,mode,git_head,status,summary_json,reverted_at,created_at,updated_at";

impl Db {
    pub(crate) fn interrupt_workspace_undo_records(&self) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE workspace_undo_records SET status='unavailable',updated_at=?1,
             summary_json=json_set(summary_json,'$.conflicts',json(?2)) WHERE status='recording'",
                params![
                    now(),
                    json(&[RevertConflict {
                        rel_path: String::new(),
                        reason: "上次应用退出时，这轮快照尚未完成。".into(),
                    }])?
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn workspace_undo_dir(&self) -> Result<PathBuf, String> {
        let data = self
            .conn
            .path()
            .and_then(|p| Path::new(p).parent())
            .ok_or("工作区撤销需要磁盘会话数据库。")?;
        let path = data.join("workspace-undo");
        fs::create_dir_all(&path).map_err(|e| file_error(&path, e))?;
        ensure_within(data, &path)
    }

    fn set_undo_status(
        &self,
        run: &str,
        previous: &str,
        next: &str,
        summary: &WorkspaceUndoSummary,
    ) -> Result<(), String> {
        let count = self.conn.execute(
            "UPDATE workspace_undo_records SET status=?1, summary_json=?2, updated_at=?3, \
             reverted_at=CASE WHEN ?1='reverted' THEN ?3 ELSE NULL END WHERE run_id=?4 AND status=?5",
            params![next, json(summary)?, now(), run, previous],
        ).map_err(db_error)?;
        if count != 1 {
            return Err("撤销记录已发生变化。".into());
        }
        Ok(())
    }

    pub fn list_workspace_undo_records(
        &self,
        conversation: &str,
    ) -> Result<Vec<WorkspaceUndoRecord>, String> {
        let mut query = self
            .conn
            .prepare(&format!(
                "SELECT {RECORD_COLUMNS} FROM workspace_undo_records \
             WHERE conversation_id=? AND status<>'recording' ORDER BY created_at DESC,rowid DESC",
            ))
            .map_err(db_error)?;
        let result = query
            .query_map([conversation], read_record)
            .map_err(db_error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_error)?;
        Ok(result)
    }

    pub fn revert_workspace_run(
        &self,
        conversation: &str,
        run: &str,
    ) -> Result<RevertOutcome, String> {
        let mut record = self.workspace_undo_record(conversation, run)?;
        if record.status != UndoStatus::Ready {
            return Err("这条记录当前不可撤销。".into());
        }
        let root = self.idle_undo_root(&record)?;
        let storage = self.workspace_undo_dir()?;

        // Preflight all outstanding targets before changing any files.
        let mut conflicts = Vec::new();
        let mut restore = Vec::new();
        for (index, file) in record
            .summary
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.reverted)
        {
            match preflight(&root, &storage, run, file) {
                Ok(snapshot) => restore.push((index, snapshot)),
                Err(reason) => conflicts.push(RevertConflict {
                    rel_path: file.rel_path.clone(),
                    reason,
                }),
            }
        }
        let mut reverted_files = Vec::new();
        if conflicts.is_empty() {
            for (index, snapshot) in restore {
                let file = &mut record.summary.files[index];
                match restore_file(&root, file, snapshot) {
                    Ok(()) => {
                        file.reverted = true;
                        reverted_files.push(file.rel_path.clone());
                    }
                    Err(reason) => {
                        conflicts.push(RevertConflict {
                            rel_path: file.rel_path.clone(),
                            reason,
                        });
                        break;
                    }
                }
            }
        }
        let (status, next) = if conflicts.is_empty() {
            (UndoStatus::Reverted, "reverted")
        } else {
            (UndoStatus::Conflict, "conflict")
        };
        record.summary.conflicts.clone_from(&conflicts);
        self.set_undo_status(run, "ready", next, &record.summary)?;
        Ok(RevertOutcome {
            status,
            reverted_files,
            conflicts,
        })
    }

    fn workspace_undo_record(
        &self,
        conversation: &str,
        run: &str,
    ) -> Result<WorkspaceUndoRecord, String> {
        self.conn.query_row(&format!(
            "SELECT {RECORD_COLUMNS} FROM workspace_undo_records WHERE conversation_id=? AND run_id=?",
        ), params![conversation, run], read_record).optional().map_err(db_error)?
            .ok_or("当前会话没有这条撤销记录。".into())
    }

    fn idle_undo_root(&self, record: &WorkspaceUndoRecord) -> Result<PathBuf, String> {
        let root = undo_root(record)?;
        let root_paths = self
            .conn
            .prepare("SELECT workspace_root FROM workspace_undo_records WHERE status='recording'")
            .and_then(|mut st| {
                st.query_map([], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(db_error)?;
        if root_paths
            .iter()
            .any(|active| related_paths(Path::new(active), &root))
        {
            return Err("这个工作区仍有任务正在运行。".into());
        }

        Ok(root)
    }

    pub fn revert_workspace_file(
        &self,
        conversation: &str,
        run: &str,
        rel: &str,
    ) -> Result<RevertOutcome, String> {
        let mut record = self.workspace_undo_record(conversation, run)?;
        let previous = match record.status {
            UndoStatus::Ready => "ready",
            UndoStatus::Conflict => "conflict",
            _ => return Err("这条记录当前不可撤销。".into()),
        };
        let root = self.idle_undo_root(&record)?;
        let storage = self.workspace_undo_dir()?;
        let entry = record
            .summary
            .files
            .iter_mut()
            .find(|entry| entry.rel_path == rel)
            .ok_or("此轮没有该文件的撤销记录。")?;
        if entry.reverted {
            return Err("此文件已回滚。".into());
        }
        let result = preflight(&root, &storage, run, entry)
            .and_then(|snapshot| restore_file(&root, entry, snapshot));
        record
            .summary
            .conflicts
            .retain(|conflict| conflict.rel_path != rel);
        if let Err(reason) = result {
            let conflict = RevertConflict {
                rel_path: rel.into(),
                reason,
            };
            record.summary.conflicts.push(conflict.clone());
            // Keep the run usable for other files after a single-file conflict.
            self.set_undo_status(run, previous, previous, &record.summary)?;
            return Ok(RevertOutcome {
                status: UndoStatus::Conflict,
                reverted_files: vec![],
                conflicts: vec![conflict],
            });
        }
        entry.reverted = true;
        let (status, next) = if record
            .summary
            .files
            .iter()
            .all(|file| !file.revertable || file.reverted)
        {
            (UndoStatus::Reverted, "reverted")
        } else {
            (UndoStatus::Ready, "ready")
        };
        self.set_undo_status(run, previous, next, &record.summary)?;
        Ok(RevertOutcome {
            status,
            reverted_files: vec![rel.into()],
            conflicts: record.summary.conflicts,
        })
    }

    pub fn read_workspace_undo_diff(
        &self,
        conversation: &str,
        run: &str,
        rel: &str,
    ) -> Result<WorkspaceFileDiff, String> {
        let record = self.workspace_undo_record(conversation, run)?;
        let entry = record
            .summary
            .files
            .iter()
            .find(|entry| entry.rel_path == rel)
            .ok_or("此轮没有该文件的变更记录。")?;
        if !entry.revertable {
            return Err(entry.note.clone().ok_or("缺少原始文件记录。")?);
        }
        let root = undo_root(&record)?;
        let storage = self.workspace_undo_dir()?;
        let matches = disk_state(&root, rel)?.matches(entry.after_hash.as_deref());
        let before = match entry.before_hash.as_deref() {
            Some(hash) => {
                read_verified_snapshot(
                    &storage,
                    run,
                    "pre",
                    entry
                        .pre_snapshot_file
                        .as_deref()
                        .ok_or("缺少变更前快照。")?,
                    hash,
                )?
                .data
            }
            None if entry.change_kind == "created" => Vec::new(),
            None => return Err("缺少变更前哈希。".into()),
        };
        let after = match (
            entry.after_hash.as_deref(),
            entry.post_snapshot_file.as_deref(),
        ) {
            (Some(hash), Some(name)) => {
                read_verified_snapshot(&storage, run, "post", name, hash)?.data
            }
            (Some(hash), None) if matches => {
                let data = snapshot_data(&root, rel, FILE_LIMIT)?;
                if hash_bytes(&data) != hash {
                    return Err("读取历史 Diff 时工作区文件已变化。".into());
                }
                data
            }
            (Some(_), None) => {
                let message = "历史记录缺少变更后快照，且当前文件与该轮哈希不一致。";
                return Err(match &entry.post_snapshot_note {
                    Some(note) => format!("{message} {note}"),
                    None => message.into(),
                });
            }
            (None, _) if entry.change_kind == "deleted" => Vec::new(),
            (None, _) => return Err("缺少变更后哈希。".into()),
        };
        let mut diff = diff_bytes(run, entry, matches, &before, &after);
        diff.reverted |= record.status == UndoStatus::Reverted;
        Ok(diff)
    }
}

fn undo_root(record: &WorkspaceUndoRecord) -> Result<PathBuf, String> {
    let saved = Path::new(&record.workspace_root);
    let root = dunce::canonicalize(saved).map_err(|e| file_error(saved, e))?;
    if root != saved {
        return Err("工作区根目录已变化。".into());
    }
    check_root(&root)?;
    Ok(root)
}

struct Snapshot {
    data: Vec<u8>,
    permissions: Permissions,
}

fn preflight(
    root: &Path,
    storage: &Path,
    run: &str,
    file: &UndoFileEntry,
) -> Result<Option<Snapshot>, String> {
    if !file.revertable {
        return Err(file.note.clone().ok_or("撤销记录缺少不可恢复原因。")?);
    }
    if !disk_state(root, &file.rel_path)?.matches(file.after_hash.as_deref()) {
        return Err("路径或文件内容已改变。".into());
    }
    let Some(expected) = &file.before_hash else {
        return Ok(None);
    };
    let name = file
        .pre_snapshot_file
        .as_deref()
        .ok_or("撤销记录缺少原始文件快照。")?;
    read_verified_snapshot(storage, run, "pre", name, expected).map(Some)
}

fn read_verified_snapshot(
    storage: &Path,
    run: &str,
    side: &str,
    name: &str,
    expected: &str,
) -> Result<Snapshot, String> {
    if uuid::Uuid::parse_str(name).is_err() {
        return Err("快照标识无效。".into());
    }
    let rel = format!("{run}/{side}/{name}");
    let (path, _) = checked_target(storage, &rel)?;
    let data = snapshot_data(storage, &rel, FILE_LIMIT)?;
    if hash_bytes(&data) != expected {
        return Err(format!("{side} 快照的哈希校验失败。"));
    }
    let permissions = fs::metadata(&path)
        .map_err(|e| file_error(&path, e))?
        .permissions();
    Ok(Snapshot { data, permissions })
}

fn restore_file(
    root: &Path,
    entry: &UndoFileEntry,
    snapshot: Option<Snapshot>,
) -> Result<(), String> {
    let (target, _) = checked_target(root, &entry.rel_path)?;
    let parent = target.parent().ok_or("恢复目标缺少父目录。")?;
    if !disk_state(root, &entry.rel_path)?.matches(entry.after_hash.as_deref()) {
        return Err("文件在撤销期间发生变化。".into());
    }
    fs::create_dir_all(parent).map_err(|e| file_error(parent, e))?;
    let (target, _) = checked_target(root, &entry.rel_path)?;
    let staging = tempfile::Builder::new()
        .prefix(".hino-undo-")
        .tempdir_in(parent)
        .map_err(|e| file_error(parent, e))?;
    let held = staging.path().join("current");
    let original = snapshot
        .map(|snapshot| -> Result<_, String> {
            let mut file = tempfile::NamedTempFile::new_in(staging.path())
                .map_err(|e| file_error(&target, e))?;
            file.write_all(&snapshot.data)
                .and_then(|_| set_permissions(file.as_file(), &snapshot.permissions))
                .and_then(|_| file.as_file().sync_all())
                .map_err(|e| file_error(&target, e))?;
            Ok(file)
        })
        .transpose()?;

    let occupied = entry.after_hash.is_some();
    if occupied {
        fs::rename(&target, &held).map_err(|e| file_error(&target, e))?;
    }
    let result = (|| {
        if occupied && !disk_state(staging.path(), "current")?.matches(entry.after_hash.as_deref())
        {
            return Err("文件在撤销期间发生变化。".into());
        }
        if let Some(original) = original {
            original
                .persist_noclobber(&target)
                .map_err(|e| file_error(&target, e.error))?;
        }
        if !disk_state(root, &entry.rel_path)?.matches(entry.before_hash.as_deref()) {
            return Err("写回后的文件哈希与原始快照不符，或路径已被重新占用。".into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        if occupied {
            // A no-clobber link restores the captured bytes if the slot is
            // still vacant. Otherwise retain those bytes at a reported path.
            if let Err(restore) = fs::hard_link(&held, &target) {
                let backup = staging.keep().join("current");
                return Err(format!(
                    "{error} 无法移回原文件（{restore}），文件保留于 {}。",
                    backup.display()
                ));
            }
        }
        staging.close().map_err(|e| file_error(parent, e))?;
        return Err(error);
    }
    staging.close().map_err(|e| file_error(parent, e))?;
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileDiff {
    pub run_id: String,
    pub rel_path: String,
    pub change_kind: String,
    pub is_binary: bool,
    pub truncated: bool,
    pub current_matches_after: bool,
    pub reverted: bool,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: &'static str,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

fn diff_bytes(
    run: &str,
    entry: &UndoFileEntry,
    matches: bool,
    before: &[u8],
    after: &[u8],
) -> WorkspaceFileDiff {
    let mut diff = WorkspaceFileDiff {
        run_id: run.into(),
        rel_path: entry.rel_path.clone(),
        change_kind: entry.change_kind.clone(),
        is_binary: false,
        truncated: false,
        current_matches_after: matches,
        reverted: entry.reverted,
        added_lines: 0,
        removed_lines: 0,
        lines: Vec::new(),
    };
    let (Ok(before), Ok(after)) = (std::str::from_utf8(before), std::str::from_utf8(after)) else {
        diff.is_binary = true;
        return diff;
    };
    if before.contains('\0') || after.contains('\0') {
        diff.is_binary = true;
        return diff;
    }
    let (old, old_cut) = diff_input(before);
    let (new, new_cut) = diff_input(after);
    diff.truncated = old_cut || new_cut;
    let stride = new.len() + 1;
    let mut lcs = vec![0u16; (old.len() + 1) * stride];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lcs[i * stride + j] = if old[i] == new[j] {
                1 + lcs[(i + 1) * stride + j + 1]
            } else {
                lcs[(i + 1) * stride + j].max(lcs[i * stride + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::with_capacity(old.len() + new.len());
    let mut changes = Vec::new();
    while i < old.len() || j < new.len() {
        let (kind, from, to, text) = if i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
            ("context", Some(i), Some(j), old[i - 1])
        } else if i < old.len()
            && (j == new.len() || lcs[(i + 1) * stride + j] >= lcs[i * stride + j + 1])
        {
            i += 1;
            diff.removed_lines += 1;
            ("remove", Some(i), None, old[i - 1])
        } else {
            j += 1;
            diff.added_lines += 1;
            ("add", None, Some(j), new[j - 1])
        };
        if kind != "context" {
            changes.push(lines.len());
        }
        lines.push(DiffLine {
            kind,
            old_line: from,
            new_line: to,
            text: text.trim_end_matches(['\r', '\n']).into(),
        });
    }
    let mut visible = vec![false; lines.len()];
    for index in changes {
        let end = (index + 4).min(visible.len());
        visible[index.saturating_sub(3)..end].fill(true);
    }
    diff.lines = lines
        .into_iter()
        .zip(visible)
        .filter_map(|(line, visible)| visible.then_some(line))
        .collect();
    diff
}

fn diff_input(text: &str) -> (Vec<&str>, bool) {
    const LIMIT: usize = 256 * 1024;
    const LINES: usize = 4000;
    let prefix = &text[..text.floor_char_boundary(LIMIT)];
    let mut iter = prefix.split_inclusive('\n');
    let mut lines: Vec<_> = iter.by_ref().take(LINES).collect();
    let line_cut = iter.next().is_some();
    if prefix.len() < text.len()
        && !line_cut
        && lines.last().is_some_and(|line| !line.ends_with('\n'))
    {
        lines.pop();
    }
    (lines, line_cut || prefix.len() < text.len())
}
