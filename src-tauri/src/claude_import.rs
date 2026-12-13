//! Stage 3 one-way import of the user's own Claude Code extensions.
//!
//! The source directory is external material and is only read. Hino writes the
//! selected categories into its isolated config root; credentials, transcripts,
//! caches, `permissions.allow`, `env`, `apiKeyHelper` and `model` never import.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

const CATEGORIES: &[(&str, &str)] = &[
    ("skills", "Skills"),
    ("agents", "Agents"),
    ("commands", "Commands"),
    ("plugins", "Plugins"),
    ("settings", "Hooks 与设置"),
    ("claudeMd", "CLAUDE.md"),
    ("rules", "rules"),
    ("mcp", "用户级 MCP"),
];

const SETTINGS_EXCLUDED: &[(&str, &str)] = &[
    ("env", "认证/模型环境变量由 Hino 全局模型注入"),
    ("apiKeyHelper", "认证辅助脚本不导入"),
    ("model", "模型由 Hino 全局模型配置"),
];
const CACHE: &[&str] = &[".git", "tmp", "temp", "downloads", "download-cache"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    source_root: String,
    categories: Vec<ImportCategory>,
    skipped: Vec<ImportSkip>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCategory {
    id: String,
    label: String,
    items: Vec<ImportItem>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItem {
    name: String,
    source: String,
    target: String,
    conflict: bool,
    kind: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSkip {
    path: String,
    reason: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSelection {
    categories: Vec<String>,
    overwrite: bool,
    #[serde(default)]
    skill_reviews: std::collections::BTreeMap<String, String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    imported: Vec<ImportResult>,
    skipped: Vec<ImportSkip>,
    written: WrittenInventory,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    category: String,
    name: String,
    action: String,
    target: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WrittenInventory {
    skills: usize,
    agents: usize,
    commands: usize,
    plugins: usize,
    rules: usize,
    claude_md: bool,
    hooks: usize,
    mcp: usize,
}

fn default_source() -> Result<PathBuf, String> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|home| home.join(".claude"))
        .ok_or_else(|| "无法确定用户目录，请手动填写导入源。".to_string())
}

fn source_root(value: Option<&str>) -> Result<PathBuf, String> {
    let path = match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => PathBuf::from(value),
        None => default_source()?,
    };
    if !path.is_absolute() {
        return Err("导入源必须是绝对路径。".into());
    }
    if !path.is_dir() {
        return Err(format!("导入源不是可读取的文件夹：{}", path.display()));
    }
    Ok(path)
}

fn config_root(db: &crate::db::Db) -> Result<PathBuf, String> {
    db.claude_config_root()
        .ok_or_else(|| "导入需要磁盘会话数据库。".to_string())
}

fn target(root: &Path, relative: &Path) -> PathBuf {
    root.join(relative)
}

fn skip_from_path(path: &Path, reason: &str) -> ImportSkip {
    ImportSkip {
        path: path.to_string_lossy().into_owned(),
        reason: reason.into(),
    }
}

fn relative_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn entry_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} 不是有效 JSON：{e}", path.display()))?;
    if !value.is_object() {
        return Err(format!("{} 必须是 JSON 对象。", path.display()));
    }
    Ok(value)
}

fn setting_items(source: &Path, root: &Path) -> (Vec<ImportItem>, Vec<ImportSkip>) {
    let file = source.join("settings.json");
    if !file.is_file() {
        return (Vec::new(), Vec::new());
    }
    let Some(settings) = read_json(&file).ok() else {
        return (
            Vec::new(),
            vec![skip_from_path(&file, "settings.json 无效，未导入")],
        );
    };
    let target_file = root.join("settings.json");
    let existing = if target_file.is_file() {
        read_json(&target_file).ok()
    } else {
        None
    };
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for (key, _) in settings.as_object().into_iter().flatten() {
        if let Some((_, reason)) = SETTINGS_EXCLUDED.iter().find(|(name, _)| name == key) {
            skipped.push(skip_from_path(
                &file,
                &format!("不导入 settings.{key}：{reason}"),
            ));
            continue;
        }
        if key == "permissions" {
            items.push(ImportItem {
                name: "permissions.deny".into(),
                source: file.to_string_lossy().into_owned(),
                target: target_file.to_string_lossy().into_owned(),
                conflict: existing
                    .as_ref()
                    .and_then(|value| value.pointer("/permissions/deny"))
                    .is_some(),
                kind: "merge".into(),
            });
            skipped.push(skip_from_path(
                &file,
                "settings.permissions.allow 默认不导入，避免绕过 Hino 审批",
            ));
            continue;
        }
        items.push(ImportItem {
            name: key.clone(),
            source: file.to_string_lossy().into_owned(),
            target: target_file.to_string_lossy().into_owned(),
            conflict: existing
                .as_ref()
                .is_some_and(|value| value.get(key).is_some()),
            kind: if key == "hooks" { "merge" } else { "copy" }.into(),
        });
    }
    (items, skipped)
}

fn mcp_items(source: &Path, existing: &[crate::mcp_registry::McpServerEntry]) -> (Vec<ImportItem>, Vec<ImportSkip>) {
    let source_file = source
        .parent()
        .map(|home| home.join(".claude.json"))
        .unwrap_or_else(|| source.join(".claude.json"));
    let config = match fs::symlink_metadata(&source_file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (vec![], vec![]),
        Err(error) => return (vec![], vec![skip_from_path(&source_file, &error.to_string())]),
        Ok(metadata) if metadata.file_type().is_symlink() || is_reparse(&metadata) => {
            return (vec![], vec![skip_from_path(&source_file, "链接/重解析点，未读取")]);
        }
        Ok(_) => match read_json(&source_file) {
            Ok(config) => config,
            Err(error) => return (vec![], vec![skip_from_path(&source_file, &error)]),
        },
    };
    let Some(servers) = config.get("mcpServers").and_then(Value::as_object) else {
        return (Vec::new(), Vec::new());
    };
    let mut skipped = vec![skip_from_path(
        &source_file,
        "只读取 mcpServers，不复制登录态、项目记录等其余字段",
    )];
    let items = servers.iter().filter_map(|(name, config)| {
        let supported = match config.get("type") {
            None => true,
            Some(value) => matches!(value.as_str(), Some("stdio" | "http" | "sse")),
        };
        if !supported {
            skipped.push(skip_from_path(&source_file, &format!("MCP {name} 的传输方式无法导入注册表（支持 stdio / HTTP / SSE）")));
            return None;
        }
        Some(ImportItem {
            name: name.clone(),
            source: source_file.to_string_lossy().into_owned(),
            target: "mcp_servers".into(),
            conflict: existing.iter().any(|server| server.slug == *name),
            kind: "merge".into(),
        })
    }).collect();
    (items, skipped)
}

fn plugin_payloads(
    source: &Path,
    root: &Path,
    relative: &Path,
    depth: usize,
    items: &mut Vec<ImportItem>,
    skipped: &mut Vec<ImportSkip>,
) {
    if depth > 6 {
        return;
    }
    let dir = source.join(relative);
    if !dir.is_dir() {
        return;
    }
    if dir.join(".claude-plugin").join("plugin.json").is_file() {
        items.push(ImportItem {
            name: relative_string(relative),
            source: dir.to_string_lossy().into_owned(),
            target: plugin_target(root, relative)
                .to_string_lossy()
                .into_owned(),
            conflict: plugin_target(root, relative).exists(),
            kind: "dir".into(),
        });
        for name in CACHE.iter().chain(std::iter::once(&"node_modules")) {
            let cache = dir.join(name);
            if cache.exists() {
                skipped.push(skip_from_path(&cache, "插件载荷内的缓存/外部依赖，未复制"));
            }
        }
        return;
    }
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) => {
            skipped.push(skip_from_path(
                &dir,
                &format!("无法读取插件目录：{error}"),
            ));
            return;
        }
    };
    let mut sorted = entries
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    sorted.sort();
    for path in sorted {
        let name = entry_name(&path);
        if CACHE.contains(&name.as_str()) || name == "node_modules" {
            skipped.push(skip_from_path(
                &path,
                "插件缓存/外部依赖，未整体复制",
            ));
            continue;
        }
        let child = relative.join(&name);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                skipped.push(skip_from_path(
                    &path,
                    &format!("无法读取条目：{error}"),
                ));
                continue;
            }
        };
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            skipped.push(skip_from_path(&path, "链接/重解析点，未导入"));
            continue;
        }
        if metadata.is_dir() {
            plugin_payloads(source, root, &child, depth + 1, items, skipped);
        } else if (depth == 0 && ["installed_plugins.json", "known_marketplaces.json"].contains(&name.as_str()))
            || (name == "marketplace.json" && dir.file_name().is_some_and(|v| v == ".claude-plugin"))
        {
            items.push(ImportItem { name:relative_string(&child), source:path.to_string_lossy().into_owned(), target:plugin_target(root, &child).to_string_lossy().into_owned(), conflict:plugin_target(root, &child).exists(), kind:"registration".into() });
        } else {
            skipped.push(skip_from_path(&path, "插件缓存条目，未导入"));
        }
    }
}

#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_metadata: &fs::Metadata) -> bool {
    false
}

fn plugin_target(root: &Path, relative: &Path) -> PathBuf {
    root.join("plugins").join(relative)
}

fn relocate_plugin_path(path: &Path, source_plugins: &Path, root: &Path) -> Result<PathBuf, String> {
    let path = fs::canonicalize(path).map_err(|e| format!("插件路径不可读取：{e}"))?;
    let relative = path.strip_prefix(source_plugins).map_err(|_| "插件路径位于选定源目录之外，未导入加载".to_string())?;
    Ok(root.join("plugins").join(relative))
}

fn write_plugin_registration(source: &Path, root: &Path, item: &ImportItem, overwrite: bool, skipped: &mut Vec<ImportSkip>) -> Result<bool, String> {
    let dest = Path::new(&item.target);
    let source_plugins = fs::canonicalize(source.join("plugins")).map_err(|e| format!("无法定位插件源：{e}"))?;
    let file = Path::new(&item.source);
    let mut value = read_json(file)?;
    match entry_name(file).as_str() {
        "installed_plugins.json" => {
            let mut plugins = Map::new();
            for (id, entries) in value["plugins"].as_object().ok_or("插件用户登记格式无效。")? {
                let entries = match value["version"].as_u64() {
                    Some(1) => std::slice::from_ref(entries),
                    Some(2) => entries.as_array().ok_or("插件登记列表无效。")?.as_slice(),
                    _ => return Err("不支持的插件登记版本。".into()),
                };
                let mut users = Vec::new();
                for entry in entries.iter().filter(|e| value["version"] == 1 || e["scope"] == "user") {
                    let path = Path::new(entry["installPath"].as_str().ok_or("插件登记缺少 installPath。")?);
                    match relocate_plugin_path(path, &source_plugins, root) {
                        Ok(path) => { let mut entry = entry.clone(); entry["installPath"] = serde_json::json!(path); entry["scope"] = serde_json::json!("user"); users.push(entry); }
                        Err(error) => skipped.push(skip_from_path(path, &error)),
                    }
                }
                if !users.is_empty() { plugins.insert(id.clone(), Value::Array(users)); }
            }
            value = serde_json::json!({"version":2,"plugins":plugins});
        }
        "known_marketplaces.json" => {
            let mut markets = Map::new();
            for (id, market) in value.as_object().expect("read_json object") {
                let mut market = market.clone();
                let path = Path::new(market["installLocation"].as_str().ok_or("Marketplace 缺少 installLocation。")?);
                match relocate_plugin_path(path, &source_plugins, root) {
                    Ok(path) => market["installLocation"] = serde_json::json!(path),
                    Err(error) => { skipped.push(skip_from_path(path, &error)); continue; }
                }
                if matches!(market["source"]["source"].as_str(), Some("directory" | "file")) {
                    let path = Path::new(market["source"]["path"].as_str().ok_or("Marketplace 缺少目录源路径。")?);
                    match relocate_plugin_path(path, &source_plugins, root) {
                        Ok(path) => market["source"]["path"] = serde_json::json!(path),
                        Err(error) => { skipped.push(skip_from_path(path, &error)); continue; }
                    }
                }
                markets.insert(id.clone(), market);
            }
            value = Value::Object(markets);
        }
        "marketplace.json" => {
            let base = file.parent().and_then(Path::parent).ok_or("Marketplace manifest 路径无效。")?;
            let mut plugins = Vec::new();
            for plugin in value["plugins"].as_array().ok_or("Marketplace 插件列表无效。")? {
                let mut plugin = plugin.clone();
                if let Some(raw) = plugin["source"].as_str() {
                    let path = base.join(raw);
                    match relocate_plugin_path(&path, &source_plugins, root) {
                        Ok(mapped) => { if Path::new(raw).is_absolute() { plugin["source"] = serde_json::json!(mapped); } }
                        Err(error) => { skipped.push(skip_from_path(&path, &error)); continue; }
                    }
                }
                plugins.push(plugin);
            }
            value["plugins"] = Value::Array(plugins);
        }
        _ => unreachable!("registration items are selected by filename"),
    }
    if dest.is_file() {
        let mut existing = read_json(dest)?;
        match entry_name(file).as_str() {
            "marketplace.json" => {
                let plugins = existing["plugins"].as_array_mut().ok_or("现有 Marketplace 插件列表无效。")?;
                for incoming in value["plugins"].as_array().expect("validated array") {
                    if let Some(current) = plugins.iter_mut().find(|p| p["name"] == incoming["name"]) {
                        if overwrite { *current = incoming.clone(); }
                    } else { plugins.push(incoming.clone()); }
                }
                value = existing;
            }
            name => {
                let current = if name == "installed_plugins.json" { &mut existing["plugins"] } else { &mut existing };
                let incoming = if name == "installed_plugins.json" { &value["plugins"] } else { &value };
                let current = current.as_object_mut().ok_or("现有插件登记格式无效。")?;
                for (id, entry) in incoming.as_object().expect("validated object") {
                    if overwrite || !current.contains_key(id) { current.insert(id.clone(), entry.clone()); }
                }
                value = existing;
            }
        }
    }
    fs::create_dir_all(dest.parent().expect("plugin destination parent")).map_err(|e| format!("无法创建插件登记目录：{e}"))?;
    fs::write(dest, serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?).map_err(|e| format!("无法写入插件登记：{e}"))?;
    Ok(true)
}

/// Loose payloads need --plugin-dir. Marketplace payloads retain their native
/// registration and identity, including disabled state and version selection.
pub(crate) fn local_plugins(root: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = root.join("plugins");
    if !dir.exists() { return Ok(Vec::new()); }
    let registry = dir.join("installed_plugins.json");
    let registry = if registry.is_file() { read_json(&registry)? } else { serde_json::json!({"plugins":{}}) };
    let mut registered = Vec::new();
    for entries in registry["plugins"].as_object().ok_or("插件登记格式无效。")?.values() {
        for entry in entries.as_array().ok_or("插件登记列表无效。")? {
            registered.push(PathBuf::from(entry["installPath"].as_str().ok_or("插件登记路径无效。")?));
        }
    }
    let mut plugins = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("无法读取导入插件目录：{e}"))? {
        let entry = entry.map_err(|e| format!("无法读取插件条目：{e}"))?;
        let metadata = fs::symlink_metadata(entry.path()).map_err(|e| format!("无法读取插件元数据：{e}"))?;
        let name = entry_name(&entry.path());
        if metadata.is_dir() && !metadata.file_type().is_symlink() && !is_reparse(&metadata)
            && !CACHE.contains(&name.as_str()) && !["cache", "marketplaces", "node_modules"].contains(&name.as_str())
            && entry.path().join(".claude-plugin/plugin.json").is_file()
            && !registered.contains(&entry.path())
        { plugins.push(entry.path()); }
    }
    plugins.sort();
    Ok(plugins)
}

fn directory_items(
    category: &str,
    source: &Path,
    root: &Path,
    skipped: &mut Vec<ImportSkip>,
) -> Vec<ImportItem> {
    let dir = source.join(category);
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut entries = match fs::read_dir(&dir) {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect::<Vec<_>>(),
        Err(error) => {
            skipped.push(skip_from_path(&dir, &format!("无法读取目录：{error}")));
            return items;
        }
    };
    entries.sort();
    for path in entries {
        let name = entry_name(&path);
        if name == ".git" || name.starts_with('.') {
            skipped.push(skip_from_path(&path, "隐藏/缓存条目，未导入"));
            continue;
        }
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                skipped.push(skip_from_path(&path, &format!("无法读取条目：{error}")));
                continue;
            }
        };
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            skipped.push(skip_from_path(&path, "链接/重解析点，未导入"));
            continue;
        }
        let relative = Path::new(category).join(&name);
        let dest = target(root, &relative);
        items.push(ImportItem {
            name: name.clone(),
            source: path.to_string_lossy().into_owned(),
            target: dest.to_string_lossy().into_owned(),
            conflict: dest.exists(),
            kind: if metadata.is_dir() { "dir" } else { "file" }.into(),
        });
    }
    items
}

fn known_skips(source: &Path) -> Vec<ImportSkip> {
    let mut skipped = Vec::new();
    for name in [
        ".credentials.json",
        "projects",
        "settings.local.json",
        "todos",
        "statsig",
        "shell-snapshots",
        "history.jsonl",
        "debug",
        "file-history",
        "session-env",
    ] {
        let path = source.join(name);
        if path.exists() {
            skipped.push(skip_from_path(
                &path,
                "凭证/会话/缓存类内容不导入",
            ));
        }
    }
    skipped
}

pub(crate) fn preview(db: &crate::db::Db, source: Option<&str>) -> Result<ImportPreview, String> {
    let source = source_root(source)?;
    let root = config_root(db)?;
    let mut skipped = known_skips(&source);
    let mut categories = Vec::new();
    for (id, label) in CATEGORIES {
        let (items, more_skips) = match *id {
            "settings" => setting_items(&source, &root),
            "mcp" => mcp_items(&source, &db.list_mcp_servers()?),
            "plugins" => {
                let mut items = Vec::new();
                let mut skips = Vec::new();
                plugin_payloads(
                    &source.join("plugins"),
                    &root,
                    Path::new(""),
                    0,
                    &mut items,
                    &mut skips,
                );
                skipped.append(&mut skips);
                (items, Vec::new())
            }
            "claudeMd" => {
                let file = source.join("CLAUDE.md");
                let dest = root.join("CLAUDE.md");
                (
                    if file.is_file() {
                        vec![ImportItem {
                            name: "CLAUDE.md".into(),
                            source: file.to_string_lossy().into_owned(),
                            target: dest.to_string_lossy().into_owned(),
                            conflict: dest.exists(),
                            kind: "file".into(),
                        }]
                    } else {
                        Vec::new()
                    },
                    Vec::new(),
                )
            }
            _ => {
                let mut skips = Vec::new();
                let items = directory_items(id, &source, &root, &mut skips);
                skipped.append(&mut skips);
                (items, Vec::new())
            }
        };
        skipped.extend(more_skips);
        categories.push(ImportCategory {
            id: id.to_string(),
            label: label.to_string(),
            items,
        });
    }
    Ok(ImportPreview {
        source_root: source.to_string_lossy().into_owned(),
        categories,
        skipped,
    })
}

fn copy_entry(source: &Path, dest: &Path, overwrite: bool, plugin: bool) -> Result<bool, String> {
    if dest.exists() && !overwrite {
        return Ok(false);
    }
    if dest.exists() {
        if dest.is_dir() {
            fs::remove_dir_all(dest)
        } else {
            fs::remove_file(dest)
        }
        .map_err(|error| format!("无法覆盖 {}：{error}", dest.display()))?;
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建 {}：{error}", parent.display()))?;
    }
    if source.is_dir() {
        copy_tree(source, dest, plugin)?;
    } else {
        fs::copy(source, dest)
            .map_err(|error| format!("无法复制 {}：{error}", source.display()))?;
    }
    Ok(true)
}

fn copy_tree(source: &Path, dest: &Path, plugin: bool) -> Result<(), String> {
    fs::create_dir_all(dest)
        .map_err(|error| format!("无法创建 {}：{error}", dest.display()))?;
    let entries = fs::read_dir(source)
        .map_err(|error| format!("无法读取 {}：{error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取目录条目：{error}"))?;
        let path = entry.path();
        let name = entry_name(&path);
        if plugin && (CACHE.contains(&name.as_str()) || name == "node_modules") {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("无法读取 {}：{error}", path.display()))?;
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            continue;
        }
        let next = dest.join(entry.file_name());
        if metadata.is_dir() {
            copy_tree(&path, &next, plugin)?;
        } else {
            fs::copy(&path, &next)
                .map_err(|error| format!("无法复制 {}：{error}", path.display()))?;
        }
    }
    Ok(())
}

fn union_array(target: &mut Value, incoming: &Value) {
    let Some(incoming) = incoming.as_array() else {
        return;
    };
    if !target.is_array() {
        *target = Value::Array(Vec::new());
    }
    let array = target.as_array_mut().expect("array");
    for item in incoming {
        if !array.contains(item) {
            array.push(item.clone());
        }
    }
}

fn write_settings(
    source: &Path,
    dest: &Path,
    overwrite: bool,
    results: &mut Vec<ImportResult>,
    skipped: &mut Vec<ImportSkip>,
) -> Result<(), String> {
    let file = source.join("settings.json");
    if !file.is_file() {
        return Ok(());
    }
    let incoming = read_json(&file)?;
    let mut existing = if dest.is_file() {
        read_json(dest)?
    } else {
        Value::Object(Map::new())
    };
    let object = existing
        .as_object_mut()
        .ok_or("Hino 配置根 settings.json 不是 JSON 对象。")?;
    for (key, value) in incoming.as_object().into_iter().flatten() {
        if SETTINGS_EXCLUDED.iter().any(|(name, _)| name == key) {
            continue;
        }
        if key == "permissions" {
            let Some(deny) = value.get("deny") else {
                continue;
            };
            let permissions = object
                .entry("permissions")
                .or_insert_with(|| Value::Object(Map::new()));
            if !permissions.is_object() {
                skipped.push(skip_from_path(
                    &dest,
                    "现有 permissions 不是对象，未合并 deny",
                ));
                continue;
            }
            let target_deny = permissions
                .as_object_mut()
                .expect("checked object")
                .entry("deny")
                .or_insert_with(|| Value::Array(Vec::new()));
            union_array(target_deny, deny);
            results.push(ImportResult {
                category: "settings".into(),
                name: "permissions.deny".into(),
                action: "merged".into(),
                target: dest.to_string_lossy().into_owned(),
            });
            continue;
        }
        if key == "hooks" && object.contains_key("hooks") && !overwrite {
            if let (Some(target), Some(incoming_hooks)) =
                (object.get_mut("hooks"), value.as_object())
            {
                if let Some(target) = target.as_object_mut() {
                    for (event, commands) in incoming_hooks {
                        if let Some(current) = target.get_mut(event) {
                            union_array(current, commands);
                        } else {
                            target.insert(event.clone(), commands.clone());
                        }
                    }
                }
            }
            results.push(ImportResult {
                category: "settings".into(),
                name: "hooks".into(),
                action: "merged".into(),
                target: dest.to_string_lossy().into_owned(),
            });
            continue;
        }
        if object.contains_key(key) && !overwrite {
            skipped.push(skip_from_path(
                &dest,
                &format!("同名设置 {key} 已存在，未覆盖"),
            ));
            continue;
        }
        object.insert(key.clone(), value.clone());
        results.push(ImportResult {
            category: "settings".into(),
            name: key.clone(),
            action: if overwrite { "overwritten" } else { "imported" }.into(),
            target: dest.to_string_lossy().into_owned(),
        });
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建 {}：{error}", parent.display()))?;
    }
    fs::write(
        dest,
        serde_json::to_vec_pretty(&existing).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("无法写入 {}：{error}", dest.display()))
}

fn write_mcp(
    db: &crate::db::Db,
    source: &Path,
    overwrite: bool,
    results: &mut Vec<ImportResult>,
    skipped: &mut Vec<ImportSkip>,
) -> Result<(), String> {
    let source_file = source.parent().ok_or("Claude 配置源缺少父目录。")?.join(".claude.json");
    match fs::symlink_metadata(&source_file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", source_file.display())),
        Ok(metadata) if metadata.file_type().is_symlink() || is_reparse(&metadata) => {
            return Err(format!("MCP 导入源是链接或重解析点：{}", source_file.display()));
        }
        Ok(_) => {}
    }
    let incoming = read_json(&source_file)?;
    let Some(servers) = incoming.get("mcpServers") else { return Ok(()) };
    let servers = servers.as_object().ok_or("Claude mcpServers 不是 JSON 对象。")?;
    import_mcp_entries(db, &source_file, servers, overwrite, results, skipped)
}

fn import_mcp_entries(
    db: &crate::db::Db,
    source_file: &Path,
    servers: &Map<String, Value>,
    overwrite: bool,
    results: &mut Vec<ImportResult>,
    skipped: &mut Vec<ImportSkip>,
) -> Result<(), String> {
    let existing = db.list_mcp_servers()?;
    for (name, config) in servers {
        let old = existing.iter().find(|entry| entry.slug == *name);
        if old.is_some() && !overwrite {
            skipped.push(skip_from_path(source_file, &format!("同名 MCP 服务 {name} 已存在，未覆盖")));
            continue;
        }
        let mut fields = config.as_object().ok_or("Claude MCP 服务配置不是 JSON 对象。")?.clone();
        let transport = match fields.remove("type") {
            Some(value) => value,
            None => Value::String("stdio".into()),
        };
        if !matches!(transport.as_str(), Some("stdio" | "http" | "sse")) {
            skipped.push(skip_from_path(source_file, &format!("MCP {name} 的传输方式无法导入注册表（支持 stdio / HTTP / SSE）")));
            continue;
        }
        fields.insert("id".into(), serde_json::json!(old.map(|server| &server.id)));
        fields.insert("slug".into(), serde_json::json!(name));
        fields.insert("name".into(), serde_json::json!(name));
        let legacy_sse = transport == "sse";
        fields.insert("transport".into(), if legacy_sse { Value::String("http".into()) } else { transport });
        fields.insert("enabled".into(), serde_json::json!(old.is_none_or(|server| server.enabled)));
        if let Some(env) = fields.remove("env") {
            fields.insert("setEnv".into(), env);
        }
        if let Some(headers) = fields.remove("headers") {
            fields.insert("setHeaders".into(), headers);
        }
        fields.retain(|key, _| ["id", "slug", "name", "transport", "enabled", "command", "args", "cwd", "url",
            "setEnv", "setHeaders"].contains(&key.as_str()));
        let mut input: crate::mcp_registry::McpServerInput = serde_json::from_value(Value::Object(fields))
            .map_err(|error| format!("MCP {name} 的配置格式无效（行 {}，列 {}）。", error.line(), error.column()))?;
        input.legacy_sse = Some(legacy_sse);
        let saved = db.save_mcp_server(input)?;
        results.push(ImportResult {
            category: "mcp".into(),
            name: name.clone(),
            action: if old.is_some() { "overwritten" } else { "imported" }.into(),
            target: saved.id,
        });
    }
    Ok(())
}

pub(crate) fn migrate_imported_mcp(db: &crate::db::Db, root: &Path) -> Result<(), String> {
    use std::io::Write;
    let path = root.join(".claude.json");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
        Ok(metadata) if metadata.file_type().is_symlink() || is_reparse(&metadata) => {
            return Err(format!("MCP 配置文件是链接或重解析点：{}", path.display()));
        }
        Ok(_) => {}
    }
    let mut config = read_json(&path)?;
    let Some(servers) = config.get("mcpServers") else { return Ok(()) };
    let servers = servers.as_object().ok_or("Hino mcpServers 不是 JSON 对象。")?;
    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let result = import_mcp_entries(db, &path, servers, false, &mut imported, &mut skipped);
    let registered = db.list_mcp_servers()?;
    let pending: Map<String, Value> = servers.iter()
        .filter(|(slug, _)| !registered.iter().any(|server| server.slug == **slug))
        .map(|(slug, server)| (slug.clone(), server.clone()))
        .collect();
    if pending.len() != servers.len() {
        config["mcpServers"] = Value::Object(pending);
        let mut next = tempfile::NamedTempFile::new_in(root)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        next.write_all(&serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        next.as_file().sync_all().map_err(|error| format!("{}: {error}", path.display()))?;
        next.persist(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    result?;
    let pending = config["mcpServers"].as_object().ok_or("Hino mcpServers 不是 JSON 对象。")?;
    if !pending.is_empty() {
        return Err(format!("以下旧 MCP 配置无法迁入加密注册表：{}", pending.keys().cloned().collect::<Vec<_>>().join(", ")));
    }
    Ok(())
}

fn inventory(root: &Path) -> WrittenInventory {
    let count = |dir: &str| {
        fs::read_dir(root.join(dir))
            .map(|entries| entries.flatten().count())
            .unwrap_or(0)
    };
    let plugins = {
        let mut found = 0;
        let dir = root.join("plugins");
        let mut stack = vec![(dir, 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 6 {
                continue;
            }
            if dir.join(".claude-plugin").join("plugin.json").is_file() {
                found += 1;
                continue;
            }
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() {
                        stack.push((entry.path(), depth + 1));
                    }
                }
            }
        }
        found
    };
    let hooks = root
        .join("settings.json")
        .is_file()
        .then(|| read_json(&root.join("settings.json")).ok())
        .flatten()
        .and_then(|value| value.get("hooks").and_then(Value::as_object).map(|hooks| hooks.len()))
        .unwrap_or(0);
    let mcp = root
        .join(".claude.json")
        .is_file()
        .then(|| read_json(&root.join(".claude.json")).ok())
        .flatten()
        .and_then(|value| {
            value
                .get("mcpServers")
                .and_then(Value::as_object)
                .map(|servers| servers.len())
        })
        .unwrap_or(0);
    WrittenInventory {
        skills: count("skills"),
        agents: count("agents"),
        commands: count("commands"),
        plugins,
        rules: count("rules"),
        claude_md: root.join("CLAUDE.md").is_file(),
        hooks,
        mcp,
    }
}

pub(crate) fn import(
    db: &crate::db::Db,
    source: Option<&str>,
    selection: ImportSelection,
) -> Result<ImportReport, String> {
    let source = source_root(source)?;
    let root = config_root(db)?;
    if selection.categories.iter().any(|id| {
        CATEGORIES
            .iter()
            .find(|(known, _)| known == id)
            .is_none()
    }) {
        return Err("导入包含未知分类。".into());
    }
    fs::create_dir_all(&root).map_err(|error| format!("无法创建配置目录：{error}"))?;
    let mut results = Vec::new();
    let mut skipped = Vec::new();
    let skills = crate::skills_manager::SkillsManager::new(&root);
    for (id, _) in CATEGORIES {
        if !selection.categories.iter().any(|selected| selected == id) {
            continue;
        }
        match *id {
            "skills" => {
                let items = directory_items(id, &source, &root, &mut skipped);
                let mut reviewed = Vec::new();
                for item in items {
                    let preview = skills.preview_skill_source(Path::new(&item.source))?;
                    if preview.conflict && !selection.overwrite {
                        skipped.push(skip_from_path(Path::new(&item.source), "同名 Skill 已存在，未覆盖"));
                        continue;
                    }
                    let receipt = selection.skill_reviews.get(&item.source)
                        .filter(|receipt| *receipt == &preview.review_token)
                        .ok_or_else(|| format!("请先审阅完整 Skill 原文：{}", item.source))?;
                    reviewed.push((item, preview.conflict, receipt));
                }
                for (item, conflict, receipt) in reviewed {
                    skills.install_skill(Path::new(&item.source), true, selection.overwrite, receipt)?;
                    results.push(ImportResult {
                        category: "skills".into(), name: item.name, target: item.target,
                        action: if conflict { "overwritten" } else { "imported" }.into(),
                    });
                }
            }
            "settings" => write_settings(
                &source,
                &root.join("settings.json"),
                selection.overwrite,
                &mut results,
                &mut skipped,
            )?,
            "mcp" => write_mcp(db, &source, selection.overwrite, &mut results, &mut skipped)?,
            "claudeMd" => {
                let file = source.join("CLAUDE.md");
                let dest = root.join("CLAUDE.md");
                if file.is_file() {
                    let conflict = dest.exists();
                    let copied = copy_entry(&file, &dest, selection.overwrite, false)?;
                    if copied {
                        results.push(ImportResult {
                            category: id.to_string(),
                            name: "CLAUDE.md".into(),
                            action: if conflict { "overwritten" } else { "imported" }.into(),
                            target: dest.to_string_lossy().into_owned(),
                        });
                    } else {
                        skipped.push(skip_from_path(
                            &dest,
                            "同名 CLAUDE.md 已存在，未覆盖",
                        ));
                    }
                }
            }
            "plugins" => {
                let mut items = Vec::new();
                let mut more_skips = Vec::new();
                plugin_payloads(
                    &source.join("plugins"),
                    &root,
                    Path::new(""),
                    0,
                    &mut items,
                    &mut more_skips,
                );
                skipped.append(&mut more_skips);
                for item in items {
                    let dest = PathBuf::from(&item.target);
                    let copied = if item.kind == "registration" {
                        write_plugin_registration(&source, &root, &item, selection.overwrite, &mut skipped)?
                    } else {
                        copy_entry(Path::new(&item.source), &dest, selection.overwrite, true)?
                    };
                    if copied {
                        results.push(ImportResult {
                            category: id.to_string(),
                            name: item.name,
                            action: if item.conflict && selection.overwrite {
                                "overwritten"
                            } else {
                                "imported"
                            }
                            .into(),
                            target: item.target,
                        });
                    } else {
                        skipped.push(skip_from_path(&dest, "同名目标已存在，未覆盖"));
                    }
                }
                let source_settings = source.join("settings.json");
                if source_settings.is_file() {
                    let incoming = read_json(&source_settings)?;
                    if let Some(enabled) = incoming["enabledPlugins"].as_object() {
                        let registry = root.join("plugins/installed_plugins.json");
                        let registry = if registry.is_file() { read_json(&registry)? } else { serde_json::json!({"plugins":{}}) };
                        let path = root.join("settings.json");
                        let mut settings = if path.is_file() { read_json(&path)? } else { serde_json::json!({}) };
                        let target = settings.as_object_mut().expect("object").entry("enabledPlugins").or_insert_with(|| serde_json::json!({}));
                        let target = target.as_object_mut().ok_or("Hino enabledPlugins 不是对象。")?;
                        for (id, value) in enabled {
                            let loose = id.strip_suffix("@inline").is_some_and(|name| root.join("plugins").join(name).join(".claude-plugin/plugin.json").is_file());
                            if (registry["plugins"].get(id).is_some() || loose) && (selection.overwrite || !target.contains_key(id)) {
                                target.insert(id.clone(), value.clone());
                            }
                        }
                        fs::write(&path, serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?).map_err(|e| format!("无法保存插件启用状态：{e}"))?;
                        results.push(ImportResult { category:"plugins".into(), name:"enabledPlugins".into(), action:"merged".into(), target:path.to_string_lossy().into_owned() });
                    }
                }
            }
            _ => {
                let mut more_skips = Vec::new();
                let items = directory_items(id, &source, &root, &mut more_skips);
                skipped.append(&mut more_skips);
                for item in items {
                    let dest = PathBuf::from(&item.target);
                    let copied = copy_entry(Path::new(&item.source), &dest, selection.overwrite, false)?;
                    if copied {
                        results.push(ImportResult {
                            category: id.to_string(),
                            name: item.name,
                            action: if item.conflict && selection.overwrite {
                                "overwritten"
                            } else {
                                "imported"
                            }
                            .into(),
                            target: item.target,
                        });
                    } else {
                        skipped.push(skip_from_path(&dest, "同名目标已存在，未覆盖"));
                    }
                }
            }
        }
    }
    Ok(ImportReport {
        imported: results,
        skipped,
        written: WrittenInventory { mcp: db.list_mcp_servers()?.len(), ..inventory(&root) },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, crate::db::Db) {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::db::Db::open(&temp.path().join("chat.sqlite")).unwrap();
        fs::create_dir_all(temp.path().join(".claude").join("skills").join("demo")).unwrap();
        fs::write(
            temp.path().join(".claude").join("skills").join("demo").join("SKILL.md"),
            "fixture skill",
        )
        .unwrap();
        fs::write(temp.path().join(".claude").join(".credentials.json"), "{}").unwrap();
        fs::write(temp.path().join(".claude").join("CLAUDE.md"), "fixture rules").unwrap();
        (temp, db)
    }

    #[test]
    fn preview_lists_selected_categories_and_skips_credentials() {
        let (temp, db) = fixture();
        fs::write(
            temp.path().join(".claude").join("settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[]}]},"permissions":{"allow":["Read"],"deny":["Bash(rm:*)"]},"env":{"ANTHROPIC_API_KEY":"leak"},"model":"leak"}"#,
        )
        .unwrap();
        fs::write(
            temp.path().join(".claude.json"),
            r#"{"mcpServers":{"fixture":{"command":"node"}},"projects":{"C:\\x":{"allowed":true}}}"#,
        )
        .unwrap();
        let preview = preview(&db, Some(&temp.path().join(".claude").to_string_lossy())).unwrap();
        let skills = preview
            .categories
            .iter()
            .find(|category| category.id == "skills")
            .unwrap();
        assert_eq!(skills.items.len(), 1);
        assert!(!skills.items[0].conflict);
        let settings = preview
            .categories
            .iter()
            .find(|category| category.id == "settings")
            .unwrap();
        assert!(settings.items.iter().any(|item| item.name == "hooks"));
        assert!(preview
            .skipped
            .iter()
            .any(|item| item.path.ends_with(".credentials.json")));
        let mcp = preview
            .categories
            .iter()
            .find(|category| category.id == "mcp")
            .unwrap();
        assert_eq!(mcp.items.len(), 1);
        assert_eq!(mcp.items[0].name, "fixture");
    }

    #[test]
    fn import_filters_settings_and_never_writes_the_source() {
        let (temp, db) = fixture();
        let source = temp.path().join(".claude");
        let settings = r#"{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[]}]},"permissions":{"allow":["Read"],"deny":["Bash(rm:*)"]},"env":{"ANTHROPIC_API_KEY":"leak"},"apiKeyHelper":"leak","model":"leak"}"#;
        fs::write(source.join("settings.json"), settings).unwrap();
        fs::write(
            temp.path().join(".claude.json"),
            r#"{"mcpServers":{"fixture":{"command":"node","env":{"TOKEN":"secret"}}},"projects":{"C:\\x":{}}}"#,
        )
        .unwrap();
        let source_before = fs::read_to_string(source.join("settings.json")).unwrap();
        let report = import(
            &db,
            Some(&source.to_string_lossy()),
            ImportSelection {
                categories: vec![
                    "skills".into(),
                    "claudeMd".into(),
                    "settings".into(),
                    "mcp".into(),
                    "plugins".into(),
                ],
                overwrite: false,
                skill_reviews: {
                    let source = source.join("skills").join("demo");
                    let root = config_root(&db).unwrap();
                    let preview = crate::skills_manager::SkillsManager::new(&root)
                        .preview_skill_source(&source).unwrap();
                    [(source.to_string_lossy().into_owned(), preview.review_token)].into()
                },
            },
        )
        .unwrap();
        assert!(report.written.skills >= 1);
        assert!(report.written.claude_md);
        assert!(report.written.mcp >= 1);
        let root = db.claude_config_root().unwrap();
        let target_settings: Value =
            serde_json::from_str(&fs::read_to_string(root.join("settings.json")).unwrap()).unwrap();
        assert!(target_settings.pointer("/permissions/deny").is_some());
        assert!(target_settings.pointer("/permissions/allow").is_none());
        assert!(target_settings.get("hooks").is_some());
        for key in ["env", "apiKeyHelper", "model"] {
            assert!(target_settings.get(key).is_none(), "leaked {key}");
        }
        let servers = db.list_mcp_servers().unwrap();
        assert_eq!(servers[0].slug, "fixture");
        assert_eq!(servers[0].env_keys, ["TOKEN"]);
        assert!(!root.join(".claude.json").exists());
        assert!(!serde_json::to_string(&servers).unwrap().contains("secret"));
        assert_eq!(
            source_before,
            fs::read_to_string(source.join("settings.json")).unwrap()
        );
    }

    #[test]
    fn old_user_mcp_moves_to_dpapi_registry_and_preserves_other_native_config() {
        let (_temp, db) = fixture();
        let root = config_root(&db).unwrap();
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".claude.json");
        fs::write(&path, r#"{
            "hasCompletedOnboarding":true,
            "mcpServers":{
                "old-stdio":{"command":"node","env":{"TOKEN":"fixture-stdio"}},
                "old-sse":{"type":"sse","url":"https://example.test/sse","headers":{"Authorization":"Bearer fixture-sse"}}
            }
        }"#).unwrap();
        migrate_imported_mcp(&db, &root).unwrap();
        migrate_imported_mcp(&db, &root).unwrap();
        let config = read_json(&path).unwrap();
        assert_eq!(config["hasCompletedOnboarding"], true);
        assert_eq!(config["mcpServers"], serde_json::json!({}));
        let servers = db.enabled_mcp_runtime_configs().unwrap();
        assert_eq!(servers.len(), 2);
        assert!(servers.iter().any(|server| server.entry.slug == "old-stdio"
            && server.secrets.env["TOKEN"] == "fixture-stdio"));
        assert!(servers.iter().any(|server| server.entry.legacy_sse
            && server.secrets.headers["authorization"] == "Bearer fixture-sse"));
    }

    #[test]
    fn native_plugin_registration_relocates_merges_and_keeps_disabled() {
        let (temp, db) = fixture();
        let source = temp.path().join(".claude");
        let repo = source.join("plugins/marketplaces/fixture");
        fs::create_dir_all(repo.join(".claude-plugin")).unwrap();
        fs::write(repo.join(".claude-plugin/marketplace.json"), r#"{"name":"fixture","plugins":[]}"#).unwrap();
        fs::write(source.join("plugins/known_marketplaces.json"), serde_json::to_vec(&serde_json::json!({
            "fixture":{"source":{"source":"directory","path":repo},"installLocation":repo}
        })).unwrap()).unwrap();
        fs::write(source.join("settings.json"), r#"{"enabledPlugins":{"a@fixture":false,"b@fixture":true}}"#).unwrap();
        for name in ["a", "b"] {
            let payload = source.join("plugins").join(name);
            fs::create_dir_all(payload.join(".claude-plugin")).unwrap();
            fs::write(payload.join(".claude-plugin/plugin.json"), "{}").unwrap();
            let mut plugins = Map::new();
            plugins.insert(format!("{name}@fixture"), serde_json::json!([{"scope":"user","installPath":payload}]));
            plugins.insert("outside@fixture".into(), serde_json::json!([{"scope":"user","installPath":temp.path()}]));
            fs::write(source.join("plugins/installed_plugins.json"), serde_json::to_vec(&serde_json::json!({"version":2,"plugins":plugins})).unwrap()).unwrap();
            let report = import(&db, Some(&source.to_string_lossy()), ImportSelection { categories:vec!["plugins".into()], overwrite:false, skill_reviews: Default::default() }).unwrap();
            assert!(report.skipped.iter().any(|s| s.reason.contains("选定源目录之外")));
        }
        let root = db.claude_config_root().unwrap();
        let registry = read_json(&root.join("plugins/installed_plugins.json")).unwrap();
        for name in ["a", "b"] {
            assert_eq!(registry["plugins"][format!("{name}@fixture")][0]["installPath"], serde_json::json!(root.join("plugins").join(name)));
        }
        assert!(registry["plugins"].get("outside@fixture").is_none());
        assert!(local_plugins(&root).unwrap().is_empty());
        let settings = read_json(&root.join("settings.json")).unwrap();
        assert_eq!(settings["enabledPlugins"]["a@fixture"], false);
        assert_eq!(settings["enabledPlugins"]["b@fixture"], true);
        let markets = read_json(&root.join("plugins/known_marketplaces.json")).unwrap();
        assert_eq!(PathBuf::from(markets["fixture"]["installLocation"].as_str().unwrap()), root.join("plugins/marketplaces/fixture"));
        assert!(root.join("plugins/marketplaces/fixture/.claude-plugin/marketplace.json").is_file());
    }

    #[test]
    fn plugin_import_skips_cache_entries_but_copies_payload() {
        let (temp, db) = fixture();
        let source = temp.path().join(".claude");
        let payload = source
            .join("plugins")
            .join("cache")
            .join("market")
            .join("demo")
            .join("1.0");
        fs::create_dir_all(payload.join(".claude-plugin")).unwrap();
        fs::write(payload.join(".claude-plugin").join("plugin.json"), "{}").unwrap();
        fs::write(payload.join("README.md"), "payload").unwrap();
        fs::create_dir_all(payload.join("tmp")).unwrap();
        let report = import(
            &db,
            Some(&source.to_string_lossy()),
            ImportSelection {
                categories: vec!["plugins".into()],
                overwrite: false,
                skill_reviews: Default::default(),
            },
        )
        .unwrap();
        assert!(report
            .skipped
            .iter()
            .any(|item| item.path.ends_with("tmp")));
        assert_eq!(report.written.plugins, 1);
        let root = db.claude_config_root().unwrap();
        assert!(local_plugins(&root).unwrap().is_empty()); // no user registration
    }


}
