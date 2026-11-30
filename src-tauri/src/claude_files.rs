//! Hino 专属的 Claude Code 磁盘会话副本清理。
//!
//! 只针对本机短路径方案：调度者传入现有 `CLAUDE_CONFIG_DIR`（或用户 `.claude`）
//! 与 Hino 专用 `<数据目录>/claude-workspace`。CLI 按项目路径生成 projects 子目录名
//! （ASCII 字母数字保留，其余 UTF-16 码元替换为 '-'），会话记录为其中 UUID 命名的
//! `.jsonl`。数据库清理队列由调度者维护，这里不访问数据库、不修改配置。

use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// workspace 路径对应的 CLI projects 子目录名。
fn project_key(workspace: &Path) -> String {
    let mut key = String::new();
    for unit in workspace.to_string_lossy().encode_utf16() {
        match char::from_u32(unit as u32) {
            Some(c) if c.is_ascii_alphanumeric() => key.push(c),
            _ => key.push('-'),
        }
    }
    key
}

fn project_dir(config_root: &Path, workspace: &Path) -> PathBuf {
    config_root.join("projects").join(project_key(workspace))
}

/// 枚举本 workspace 对应的 CLI 会话 UUID。
/// 只读取该 projects 子目录下 UUID 命名的 `.jsonl` 文件名，不读取正文、不扫描其他项目。
/// 目录不存在视为无会话；其他 IO 错误明确返回 Err。
#[allow(dead_code)]
pub(crate) fn session_ids(config_root: &Path, workspace: &Path) -> Result<Vec<String>, String> {
    let dir = project_dir(config_root, workspace);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(format!("无法读取 CLI 会话目录 {}：{err}", dir.display())),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("无法读取会话目录条目 {}：{err}", dir.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|err| format!("无法读取条目类型 {}：{err}", entry.path().display()))?;
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(stem) = name.strip_suffix(".jsonl") else {
            continue;
        };
        if Uuid::parse_str(stem).is_ok() {
            ids.push(stem.to_string());
        }
    }
    ids.sort();
    Ok(ids)
}

/// 删除一个 CLI 会话的全部磁盘副本（本机短路径方案下的已知布局）。
/// `session` 必须是合法 UUID（文件系统边界）；目标不存在视为已清理，
/// 其他 IO 错误返回 Err。绝不递归删除 `.claude`、`projects`、workspace 或父目录本身。
pub(crate) fn remove_session(
    config_root: &Path,
    workspace: &Path,
    session: &str,
) -> Result<(), String> {
    let id = Uuid::parse_str(session).map_err(|_| format!("非法会话 ID，拒绝删除：{session:?}"))?;
    // 统一规范为连字符小写形式，避免大小写/简写形式与磁盘文件名不匹配。
    let name = id.to_string();
    let dir = project_dir(config_root, workspace);
    remove_if_exists(&dir.join(format!("{name}.jsonl")), &dir)?;
    remove_if_exists(&dir.join(name.as_str()), &dir)?;
    let debug_dir = config_root.join("debug");
    remove_if_exists(&debug_dir.join(format!("{name}.txt")), &debug_dir)?;
    let session_env_dir = config_root.join("session-env");
    remove_if_exists(&session_env_dir.join(name.as_str()), &session_env_dir)?;
    let file_history_dir = config_root.join("file-history");
    remove_if_exists(&file_history_dir.join(name.as_str()), &file_history_dir)?;
    let todos_dir = config_root.join("todos");
    remove_if_exists(
        &todos_dir.join(format!("{name}-agent-{name}.json")),
        &todos_dir,
    )?;
    Ok(())
}

/// 删除前核对绝对目标与父目录，拒绝经过链接/重解析点的路径。
fn ensure_within(parent: &Path, target: &Path) -> Result<(), String> {
    if !parent.is_absolute() || !target.is_absolute() || target.parent() != Some(parent) {
        return Err(format!("拒绝删除越界或非绝对路径 {}", target.display()));
    }
    for ancestor in parent.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(|e| e.to_string())?;
        if is_link_like(&metadata) {
            return Err(format!(
                "会话目录包含链接/重解析点，拒绝越界清理：{}",
                ancestor.display()
            ));
        }
    }
    let resolved_parent = parent.canonicalize().map_err(|e| e.to_string())?;
    let resolved_target = target.canonicalize().map_err(|e| e.to_string())?;
    if resolved_target.parent() != Some(resolved_parent.as_path()) {
        return Err(format!("拒绝删除解析后越界的路径 {}", target.display()));
    }
    Ok(())
}

#[cfg(windows)]
fn is_link_like(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
    // FILE_ATTRIBUTE_REPARSE_POINT
}

#[cfg(not(windows))]
fn is_link_like(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// 删除目标文件或目录；不存在视为成功。
pub(crate) fn remove_if_exists(target: &Path, parent: &Path) -> Result<(), String> {
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            if is_link_like(&metadata) {
                return Err(format!("拒绝清理链接/重解析点 {}", target.display()));
            }
            ensure_within(parent, target)?;
            if metadata.is_dir() {
                // std::fs::remove_dir_all does not follow nested symbolic links.
                fs::remove_dir_all(target)
                    .map_err(|err| format!("无法删除目录 {}：{err}", target.display()))
            } else {
                fs::remove_file(target)
                    .map_err(|err| format!("无法删除 {}：{err}", target.display()))
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("无法读取 {}：{err}", target.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_session_only_touches_target_uuid() {
        let temp = tempfile::tempdir().unwrap();
        let config_root = temp.path().join(".claude");
        let workspace = temp.path().join("data").join("claude-workspace");
        let dir = project_dir(&config_root, &workspace);
        for sub in [
            dir.clone(),
            config_root.join("debug"),
            config_root.join("session-env"),
            config_root.join("file-history"),
            config_root.join("todos"),
        ] {
            fs::create_dir_all(&sub).unwrap();
        }

        let keep = Uuid::new_v4().to_string();
        let drop = Uuid::new_v4().to_string();
        fs::write(dir.join(format!("{keep}.jsonl")), "{}").unwrap();
        fs::write(dir.join(format!("{drop}.jsonl")), "{}").unwrap();
        fs::create_dir_all(dir.join(drop.as_str())).unwrap();
        fs::write(dir.join(drop.as_str()).join("sidecar.jsonl"), "{}").unwrap();
        fs::write(config_root.join("debug").join(format!("{drop}.txt")), "x").unwrap();
        fs::create_dir_all(config_root.join("session-env").join(drop.as_str())).unwrap();
        fs::write(
            config_root
                .join("session-env")
                .join(drop.as_str())
                .join("env.json"),
            "{}",
        )
        .unwrap();
        fs::create_dir_all(config_root.join("file-history").join(drop.as_str())).unwrap();
        fs::write(
            config_root
                .join("todos")
                .join(format!("{drop}-agent-{drop}.json")),
            "{}",
        )
        .unwrap();
        // 边界外的哨兵：绝不删除。
        fs::write(config_root.join("sentinel.txt"), "keep").unwrap();
        fs::write(temp.path().join("outside-sentinel.txt"), "keep").unwrap();

        let mut ids = session_ids(&config_root, &workspace).unwrap();
        ids.sort();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&keep) && ids.contains(&drop));

        remove_session(&config_root, &workspace, &drop).unwrap();

        // 目标 UUID 的磁盘副本全部清除。
        assert!(!dir.join(format!("{drop}.jsonl")).exists());
        assert!(!dir.join(drop.as_str()).exists());
        assert!(!config_root
            .join("debug")
            .join(format!("{drop}.txt"))
            .exists());
        assert!(!config_root.join("session-env").join(drop.as_str()).exists());
        assert!(!config_root
            .join("file-history")
            .join(drop.as_str())
            .exists());
        assert!(!config_root
            .join("todos")
            .join(format!("{drop}-agent-{drop}.json"))
            .exists());
        // 其他会话与哨兵保留。
        assert!(dir.join(format!("{keep}.jsonl")).exists());
        assert!(config_root.join("sentinel.txt").exists());
        assert!(temp.path().join("outside-sentinel.txt").exists());
        assert_eq!(
            session_ids(&config_root, &workspace).unwrap(),
            vec![keep.clone()]
        );

        // 目录不存在视为无会话。
        let missing = temp.path().join("no-such-config");
        assert!(session_ids(&missing, &workspace).unwrap().is_empty());

        // 恶意 session 路径必须报错，且不删除任何文件。
        assert!(remove_session(&config_root, &workspace, "../evil").is_err());
        assert!(remove_session(&config_root, &workspace, "..").is_err());
        assert!(dir.join(format!("{keep}.jsonl")).exists());
    }
}
