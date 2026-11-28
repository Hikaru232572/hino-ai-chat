use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const MANIFEST_VERSION: u32 = 1;
pub const PLUGIN_API_VERSION: u32 = 1;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_ENTRIES: usize = 5000;
const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub manifest_version: u32,
    pub plugin_api: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub appearance: Option<AppearanceContribution>,
    #[serde(default)]
    pub ui: Option<UiContribution>,
    #[serde(default)]
    pub server: Option<ServerContribution>,
    #[serde(default)]
    pub config: Vec<ConfigField>,
    #[serde(default)]
    pub restart: RestartPolicy,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceContribution {
    pub kind: String,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub panel_alpha: Option<u8>,
    #[serde(default)]
    pub panel_blur: Option<u8>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiContribution {
    pub entry: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerContribution {
    pub entry: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestartPolicy {
    #[serde(default)]
    pub enable: bool,
    #[serde(default)]
    pub disable: bool,
    #[serde(default)]
    pub update: bool,
    /// Configuration changes require the plugin backend to restart.
    #[serde(default)]
    pub config: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigField {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_config_kind")]
    pub kind: String,
    #[serde(default, rename = "default")]
    pub default_value: Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub options: Vec<ConfigOption>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConfigOption {
    pub value: Value,
    #[serde(default)]
    pub label: String,
}

fn default_config_kind() -> String {
    "text".into()
}

impl ConfigField {
    pub fn normalized_default(&self) -> Value {
        if self.default_value.is_null() {
            match self.kind.as_str() {
                "boolean" => Value::Bool(false),
                "number" | "range" => Value::from(0.0),
                _ => Value::String(String::new()),
            }
        } else {
            self.default_value.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSchema {
    pub key: String,
    pub label: String,
    pub kind: String,
    pub default: Value,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub options: Vec<ConfigOption>,
    pub description: Option<String>,
}

impl PluginManifest {
    pub fn config_schema(&self) -> Vec<ConfigSchema> {
        self.config
            .iter()
            .map(|f| ConfigSchema {
                key: f.key.clone(),
                label: if f.label.is_empty() {
                    f.key.clone()
                } else {
                    f.label.clone()
                },
                kind: f.kind.clone(),
                default: f.normalized_default(),
                min: f.min,
                max: f.max,
                step: f.step,
                options: f.options.clone(),
                description: f.description.clone(),
            })
            .collect()
    }

    pub fn default_config(&self) -> Value {
        let mut map = serde_json::Map::new();
        for field in &self.config {
            map.insert(field.key.clone(), field.normalized_default());
        }
        Value::Object(map)
    }

    pub fn merge_config(&self, saved: Option<Value>) -> Value {
        let mut merged = match self.default_config() {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        if let Some(Value::Object(saved)) = saved {
            for field in &self.config {
                if let Some(value) = saved.get(&field.key) {
                    if validate_config_value(field, value).is_ok() {
                        merged.insert(field.key.clone(), value.clone());
                    }
                }
            }
        }
        Value::Object(merged)
    }

    pub fn validate_config(&self, values: &Value) -> Result<Value, String> {
        let Some(input) = values.as_object() else {
            return Err("插件配置必须是对象。".into());
        };
        let mut merged = match self.merge_config(None) {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        for field in &self.config {
            if let Some(value) = input.get(&field.key) {
                validate_config_value(field, value)?;
                merged.insert(field.key.clone(), value.clone());
            }
        }
        Ok(Value::Object(merged))
    }
}

fn validate_config_value(field: &ConfigField, value: &Value) -> Result<(), String> {
    let label = if field.label.is_empty() {
        &field.key
    } else {
        &field.label
    };
    match field.kind.as_str() {
        "boolean" => {
            if !value.is_boolean() {
                return Err(format!("配置「{label}」需要布尔值。"));
            }
        }
        "number" | "range" => {
            let Some(number) = value.as_f64() else {
                return Err(format!("配置「{label}」需要数字。"));
            };
            if !number.is_finite() {
                return Err(format!("配置「{label}」不是有效数字。"));
            }
            if let Some(min) = field.min {
                if number < min {
                    return Err(format!("配置「{label}」不能小于 {min}。"));
                }
            }
            if let Some(max) = field.max {
                if number > max {
                    return Err(format!("配置「{label}」不能大于 {max}。"));
                }
            }
        }
        "select" => {
            let Some(text) = value.as_str() else {
                return Err(format!("配置「{label}」需要选项值。"));
            };
            if !field
                .options
                .iter()
                .any(|option| option.value.as_str() == Some(text))
            {
                return Err(format!("配置「{label}」包含未声明的选项。"));
            }
        }
        "text" => {
            let Some(text) = value.as_str() else {
                return Err(format!("配置「{label}」需要文本。"));
            };
            if text.len() > 4000 {
                return Err(format!("配置「{label}」文本过长。"));
            }
        }
        other => return Err(format!("配置「{label}」的类型 {other} 不受支持。")),
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PluginState {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub active_version: Option<String>,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub previous_version: Option<String>,
    /// New version prepared by an update that requires a Hino restart.
    #[serde(default)]
    pub next_version: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub pending: Option<String>,
    #[serde(default)]
    pub pending_delete_data: bool,
    #[serde(default)]
    pub pending_delete_config: bool,
}

pub type PluginStates = BTreeMap<String, PluginState>;

pub struct PluginStore {
    root: PathBuf,
}

#[derive(Debug)]
pub struct PreparedPackage {
    pub manifest: PluginManifest,
    staging: PathBuf,
}

impl Drop for PreparedPackage {
    fn drop(&mut self) {
        if self.staging.exists() {
            if let Err(error) = fs::remove_dir_all(&self.staging) {
                eprintln!("清理插件暂存目录失败：{error}");
            }
        }
    }
}

impl PluginStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn staging_root(&self) -> PathBuf {
        self.root.join("staging")
    }

    pub fn versions_dir(&self, id: &str) -> PathBuf {
        self.root.join("installed").join(id).join("versions")
    }

    pub fn version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.versions_dir(id).join(version)
    }

    pub fn data_dir(&self, id: &str) -> PathBuf {
        self.root.join("data").join(id)
    }

    pub fn read_manifest(&self, id: &str, version: &str) -> Result<PluginManifest, String> {
        if !valid_id(id) || !valid_version(version) {
            return Err("插件 ID 或版本无效。".into());
        }
        let root = self.version_dir(id, version);
        let path = root.join("manifest.json");
        let text = fs::read_to_string(&path).map_err(|e| format!("无法读取插件清单：{e}"))?;
        let manifest: PluginManifest =
            serde_json::from_str(&text).map_err(|e| format!("插件清单格式无效：{e}"))?;
        if manifest.id != id || manifest.version != version {
            return Err("插件清单与安装目录不匹配。".into());
        }
        validate_manifest(&manifest, &root)?;
        Ok(manifest)
    }

    pub fn list_versions(&self, id: &str) -> Result<Vec<String>, String> {
        let dir = self.versions_dir(id);
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut versions = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| format!("无法读取插件目录：{e}"))? {
            let entry = entry.map_err(|e| format!("无法读取插件目录：{e}"))?;
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if let Some(name) = entry.file_name().to_str() {
                    versions.push(name.to_string());
                }
            }
        }
        versions.sort();
        Ok(versions)
    }

    pub fn installed_ids(&self) -> Result<Vec<String>, String> {
        let dir = self.root.join("installed");
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| format!("无法读取插件目录：{e}"))? {
            let entry = entry.map_err(|e| format!("无法读取插件目录：{e}"))?;
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                if let Some(name) = entry.file_name().to_str() {
                    ids.push(name.to_string());
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    pub fn prepare_zip(&self, zip_path: &Path) -> Result<PreparedPackage, String> {
        let file = File::open(zip_path).map_err(|_| "无法打开插件包。".to_string())?;
        if file.metadata().map_err(|e| e.to_string())?.len() > MAX_TOTAL_BYTES {
            return Err("插件包超过 100 MiB。".into());
        }
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("插件包不是有效的 ZIP：{e}"))?;
        if archive.len() > MAX_ENTRIES {
            return Err(format!("插件包文件过多（上限 {MAX_ENTRIES}）。"));
        }
        let staging = self.staging_root().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&staging).map_err(|e| format!("无法创建插件暂存目录：{e}"))?;
        match Self::unpack(&mut archive, &staging) {
            Ok(manifest) => Ok(PreparedPackage { manifest, staging }),
            Err(error) => {
                if let Err(cleanup) = fs::remove_dir_all(&staging) {
                    return Err(format!("{error}（暂存清理失败：{cleanup}）"));
                }
                Err(error)
            }
        }
    }

    fn unpack(
        archive: &mut zip::ZipArchive<File>,
        staging: &Path,
    ) -> Result<PluginManifest, String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut remaining = MAX_TOTAL_BYTES;
        let mut has_manifest = false;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|e| format!("插件包条目无效：{e}"))?;
            let name = entry.name().to_string();
            let path = name.strip_suffix('/').unwrap_or(&name);
            if !portable_relative(path) {
                return Err(format!("插件包包含不安全路径：{name}"));
            }
            if !seen.insert(path.to_uppercase()) {
                return Err(format!("插件包包含重复路径：{name}"));
            }
            if entry.unix_mode().unwrap_or(0) & 0o170000 == 0o120000 {
                return Err(format!("插件包不支持符号链接：{name}"));
            }
            let target = staging.join(path);
            if entry.is_dir() {
                fs::create_dir_all(&target).map_err(|e| format!("无法展开插件目录：{e}"))?;
                continue;
            }
            has_manifest |= name == "manifest.json";
            let limit = if name == "manifest.json" {
                remaining.min(MAX_MANIFEST_BYTES)
            } else {
                remaining
            };
            if entry.size() > limit {
                return Err(format!("插件包条目超过大小上限：{name}"));
            }
            fs::create_dir_all(target.parent().unwrap())
                .map_err(|e| format!("无法展开插件目录：{e}"))?;
            let mut file =
                File::create_new(&target).map_err(|e| format!("无法创建插件文件 {name}：{e}"))?;
            let written = io::copy(&mut (&mut entry).take(limit + 1), &mut file)
                .map_err(|e| format!("无法解压插件包条目 {name}：{e}"))?;
            if written > limit || written != entry.size() {
                return Err(format!("插件包条目大小无效：{name}"));
            }
            remaining -= written;
        }
        if !has_manifest {
            return Err("插件包根目录缺少 manifest.json。".into());
        }
        let text = fs::read_to_string(staging.join("manifest.json"))
            .map_err(|e| format!("无法读取插件清单：{e}"))?;
        let manifest = serde_json::from_str(&text).map_err(|e| format!("插件清单格式无效：{e}"))?;
        validate_manifest(&manifest, staging)?;
        Ok(manifest)
    }

    // Keep the replaced bytes until the caller has accepted the new version.
    pub fn install_prepared(
        &self,
        package: &PreparedPackage,
        replace: bool,
    ) -> Result<Option<PathBuf>, String> {
        let manifest = &package.manifest;
        let target = self.version_dir(&manifest.id, &manifest.version);
        if target.exists() && !replace {
            return Err(format!(
                "插件 {} 的版本 {} 已安装；替换同版本需要明确确认。",
                manifest.id, manifest.version
            ));
        }
        fs::create_dir_all(self.data_dir(&manifest.id))
            .map_err(|e| format!("无法创建插件数据目录：{e}"))?;
        fs::create_dir_all(target.parent().unwrap())
            .map_err(|e| format!("无法创建插件目录：{e}"))?;
        let backup = if target.exists() {
            let backup = self.staging_root().join(uuid::Uuid::new_v4().to_string());
            fs::rename(&target, &backup).map_err(|e| format!("无法暂存旧版本：{e}"))?;
            Some(backup)
        } else {
            None
        };
        if let Err(error) = fs::rename(&package.staging, &target) {
            if let Some(backup) = &backup {
                fs::rename(backup, &target).map_err(|restore| {
                    format!("无法安装插件：{error}；恢复旧文件失败：{restore}")
                })?;
            }
            return Err(format!("无法安装插件：{error}"));
        }
        Ok(backup)
    }

    #[cfg(test)]
    pub fn install_zip(
        &self,
        path: &Path,
        replace: bool,
    ) -> Result<(PluginManifest, bool), String> {
        let package = self.prepare_zip(path)?;
        let backup = self.install_prepared(&package, replace)?;
        if let Some(backup) = &backup {
            fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
        }
        Ok((package.manifest.clone(), backup.is_some()))
    }

    pub fn remove_version_dir(&self, id: &str, version: &str) -> Result<(), String> {
        let dir = self.version_dir(id, version);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("无法删除插件版本：{e}"))?;
        }
        let versions = self.versions_dir(id);
        if versions.is_dir()
            && fs::read_dir(&versions)
                .map(|mut i| i.next().is_none())
                .unwrap_or(false)
        {
            let _ = fs::remove_dir_all(self.root.join("installed").join(id));
        }
        Ok(())
    }

    pub fn delete_plugin(&self, id: &str, purge_data: bool) -> Result<(), String> {
        if !valid_id(id) {
            return Err("插件 ID 无效。".into());
        }
        let installed = self.root.join("installed").join(id);
        if installed.exists() {
            fs::remove_dir_all(&installed).map_err(|e| format!("无法删除插件：{e}"))?;
        }
        if purge_data {
            let data = self.data_dir(id);
            if data.exists() {
                fs::remove_dir_all(&data).map_err(|e| format!("无法删除插件数据：{e}"))?;
            }
        }
        Ok(())
    }
}

pub(crate) fn portable_relative(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            let stem = part.split('.').next().unwrap().to_uppercase();
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
                && !matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                && !["COM", "LPT"].iter().any(|prefix| {
                    stem.strip_prefix(prefix).is_some_and(|suffix| {
                        matches!(
                            suffix,
                            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                        )
                    })
                })
        })
}

pub fn validate_manifest(manifest: &PluginManifest, package_root: &Path) -> Result<(), String> {
    if manifest.manifest_version != MANIFEST_VERSION {
        return Err(format!(
            "清单版本 {} 不受支持（当前 {MANIFEST_VERSION}）。",
            manifest.manifest_version
        ));
    }
    if manifest.plugin_api != PLUGIN_API_VERSION {
        return Err(format!(
            "插件 API 版本 {} 与当前宿主 {PLUGIN_API_VERSION} 不兼容。",
            manifest.plugin_api
        ));
    }
    if !valid_id(&manifest.id) {
        return Err("插件 ID 必须是小写字母、数字或连字符。".into());
    }
    if manifest.name.trim().is_empty() || manifest.name.chars().count() > 80 {
        return Err("插件名称必须为 1-80 个字符。".into());
    }
    if !valid_version(&manifest.version) {
        return Err("插件版本必须形如 1.0.0。".into());
    }
    let mut seen_keys = std::collections::BTreeSet::new();
    for field in &manifest.config {
        if !valid_config_key(&field.key) || !seen_keys.insert(field.key.as_str()) {
            return Err(format!("配置键「{}」无效或重复。", field.key));
        }
        if !matches!(
            field.kind.as_str(),
            "boolean" | "number" | "range" | "select" | "text"
        ) {
            return Err(format!(
                "配置「{}」的类型 {} 不受支持。",
                field.key, field.kind
            ));
        }
        if field.kind == "select" && field.options.is_empty() {
            return Err(format!("配置「{}」缺少可选项。", field.key));
        }
        validate_config_value(field, &field.default_value)?;
    }

    let mut seen_capabilities = std::collections::BTreeSet::new();
    for capability in &manifest.capabilities {
        if !matches!(
            capability.as_str(),
            "appearance" | "ui" | "server" | "media"
        ) {
            return Err(format!("未知能力「{capability}」。"));
        }
        if !seen_capabilities.insert(capability.as_str()) {
            return Err(format!("能力「{capability}」重复声明。"));
        }
    }

    if seen_capabilities.contains("appearance") {
        let Some(appearance) = &manifest.appearance else {
            return Err("声明 appearance 能力但缺少 appearance 配置。".into());
        };
        match appearance.kind.as_str() {
            "declarative" => {
                let Some(background) = &appearance.background else {
                    return Err("声明式外观缺少 background。".into());
                };
                validate_declarative_background(background)?;
            }
            "surface" => {
                let Some(entry) = &appearance.entry else {
                    return Err("前端外观缺少 entry。".into());
                };
                ensure_entry(package_root, entry, "前端外观入口")?;
            }
            other => return Err(format!("外观类型 {other} 不受支持。")),
        }
        if appearance.panel_alpha.is_some_and(|v| v > 100)
            || appearance.panel_blur.is_some_and(|v| v > 100)
        {
            return Err("panelAlpha 和 panelBlur 必须在 0-100。".into());
        }
    } else if manifest.appearance.is_some() {
        return Err("appearance 配置需要声明 appearance 能力。".into());
    }

    if seen_capabilities.contains("ui") {
        let Some(ui) = &manifest.ui else {
            return Err("声明 ui 能力但缺少 ui 入口。".into());
        };
        ensure_entry(package_root, &ui.entry, "前端入口")?;
    } else if manifest.ui.is_some() {
        return Err("ui 入口需要声明 ui 能力。".into());
    }

    if seen_capabilities.contains("server") {
        let Some(server) = &manifest.server else {
            return Err("声明 server 能力但缺少 server 入口。".into());
        };
        ensure_entry(package_root, &server.entry, "后台入口")?;
    } else if manifest.server.is_some() {
        return Err("server 入口需要声明 server 能力。".into());
    }
    Ok(())
}

fn ensure_entry(package_root: &Path, entry: &str, label: &str) -> Result<(), String> {
    let path = Path::new(entry);
    if !portable_relative(entry) {
        return Err(format!("{label} 必须是包内相对路径。"));
    }
    let full = package_root.join(path);
    if !full.is_file() {
        return Err(format!("{label} 文件不存在：{entry}"));
    }
    Ok(())
}

fn validate_declarative_background(value: &str) -> Result<(), String> {
    let lower = value.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.len() > 500 {
        return Err("background 长度必须在 1-500 字符。".into());
    }
    if lower.contains("url(")
        || lower.contains("expression")
        || lower.contains("javascript:")
        || lower.contains('<')
    {
        return Err("background 不能包含 url 或脚本。".into());
    }
    let allowed = lower.starts_with("linear-gradient(")
        || lower.starts_with("radial-gradient(")
        || lower.starts_with("conic-gradient(")
        || lower.starts_with('#')
        || lower.starts_with("rgb(")
        || lower.starts_with("rgba(")
        || lower.starts_with("hsl(")
        || lower.starts_with("hsla(")
        || lower.starts_with("color-mix(");
    if !allowed {
        return Err("background 只接受颜色或渐变。".into());
    }
    Ok(())
}

pub fn valid_id(value: &str) -> bool {
    if value.len() > 64 || !portable_relative(value) {
        return false;
    }
    let mut previous_hyphen = false;
    for (index, ch) in value.chars().enumerate() {
        let ok = ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-';
        if !ok {
            return false;
        }
        if ch == '-' && (index == 0 || index + 1 == value.len() || previous_hyphen) {
            return false;
        }
        previous_hyphen = ch == '-';
    }
    true
}

fn valid_config_key(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

pub fn valid_version(value: &str) -> bool {
    let (core, pre) = match value.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (value, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    for part in parts {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if part.len() > 1 && part.starts_with('0') {
            return false;
        }
    }
    if let Some(pre) = pre {
        if pre.is_empty()
            || pre.len() > 40
            || !pre
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_package(dir: &Path, manifest: &str, files: &[(&str, &str)]) -> PathBuf {
        let path = dir.join("example.hino-plugin");
        let file = File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        for (name, content) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    const BASE: &str = r#"{
        "manifestVersion": 1,
        "pluginApi": 1,
        "id": "sample-appearance",
        "name": "示例外观",
        "version": "1.0.0",
        "capabilities": ["appearance"],
        "appearance": { "kind": "declarative", "background": "linear-gradient(135deg, #123 0%, #456 100%)" },
        "config": [
            { "key": "intensity", "label": "强度", "kind": "range", "default": 50, "min": 0, "max": 100 }
        ]
    }"#;

    #[test]
    fn installs_and_lists_a_valid_package() {
        let temp = tempfile::tempdir().unwrap();
        let store = PluginStore::new(temp.path().join("plugins"));
        let package = write_package(temp.path(), BASE, &[]);
        let (manifest, _) = store.install_zip(&package, false).unwrap();
        assert_eq!(manifest.id, "sample-appearance");
        assert_eq!(
            store.list_versions("sample-appearance").unwrap(),
            vec!["1.0.0"]
        );
        let manifest = store.read_manifest("sample-appearance", "1.0.0").unwrap();
        assert_eq!(manifest.default_config()["intensity"], 50.0);
    }

    #[test]
    fn rejects_incompatible_api_and_missing_ui_entry() {
        let temp = tempfile::tempdir().unwrap();
        let store = PluginStore::new(temp.path().join("plugins"));
        let bad_api = BASE.replace("\"pluginApi\": 1", "\"pluginApi\": 7");
        let package = write_package(temp.path(), &bad_api, &[]);
        assert!(store
            .install_zip(&package, false)
            .unwrap_err()
            .contains("不兼容"));

        let missing_ui = BASE.replace(
            "\"capabilities\": [\"appearance\"],",
            "\"capabilities\": [\"ui\"],",
        ).replace(
            "\"appearance\": { \"kind\": \"declarative\", \"background\": \"linear-gradient(135deg, #123 0%, #456 100%)\" },",
            "\"ui\": { \"entry\": \"ui/index.html\" },",
        );
        let package = write_package(temp.path(), &missing_ui, &[]);
        assert!(store
            .install_zip(&package, false)
            .unwrap_err()
            .contains("不存在"));
    }

    #[test]
    fn rejects_zip_traversal_and_duplicate_version_without_replace() {
        let temp = tempfile::tempdir().unwrap();
        let store = PluginStore::new(temp.path().join("plugins"));
        let package = write_package(temp.path(), BASE, &[]);
        store.install_zip(&package, false).unwrap();
        let again = store.install_zip(&package, false).unwrap_err();
        assert!(again.contains("已安装"), "{again}");
        let replaced = store.install_zip(&package, true).unwrap();
        assert!(replaced.1);

        let traversal = temp.path().join("traversal.hino-plugin");
        let file = File::create(&traversal).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options).unwrap();
        zip.write_all(BASE.as_bytes()).unwrap();
        zip.start_file("../escape.txt", options).unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
        let error = store.install_zip(&traversal, false).unwrap_err();
        assert!(
            error.contains("不安全") || error.contains("越界"),
            "{error}"
        );
        assert!(!temp.path().join("escape.txt").exists());
    }

    #[test]
    fn validates_config_ranges_and_selects() {
        let manifest: PluginManifest = serde_json::from_str(BASE).unwrap();
        let values = serde_json::json!({ "intensity": 150 });
        assert!(manifest
            .validate_config(&values)
            .unwrap_err()
            .contains("不能大于"));
        let merged = manifest
            .validate_config(&serde_json::json!({ "intensity": 30 }))
            .unwrap();
        assert_eq!(merged["intensity"], 30.0);
        assert_eq!(manifest.merge_config(None)["intensity"], 50.0);
    }

    #[test]
    fn rejects_script_background() {
        let manifest = BASE.replace(
            "linear-gradient(135deg, #123 0%, #456 100%)",
            "url(javascript:alert(1))",
        );
        let manifest: PluginManifest = serde_json::from_str(&manifest).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let error = validate_manifest(&manifest, temp.path()).unwrap_err();
        assert!(error.contains("url"), "{error}");
    }
}
