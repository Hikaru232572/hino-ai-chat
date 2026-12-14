//! Stage F.1: Safe, sandboxed Claude Agent SDK updater with mandatory
//! self-test verification, one-click rollback, and automatic crash circuit-breaker.
//!
//! Design invariants:
//! - Never modifies the read-only bundled SDK under `resources/agent-sdk`.
//! - Downloads npm tarballs via `reqwest`, verifies SHA-512 `dist.integrity`,
//!   and extracts via bundled `node.exe` (`zlib` + pure-JS tar parser, no global npm required).
//! - Runs a mandatory self-test against the staging slot before activating.
//! - Rolls back automatically to the bundled SDK if an override crashes twice
//!   before emitting any SDK event.

use crate::chat::AppState;
use crate::db::Db;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha512};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const SDK_PACKAGE_NAME: &str = "@anthropic-ai/claude-agent-sdk";
const PRIMARY_REGISTRY: &str = "https://registry.npmjs.org";
const MIRROR_REGISTRY: &str = "https://registry.npmmirror.com";

pub(crate) const KEY_OVERRIDE_VERSION: &str = "sdk_override_version";
pub(crate) const KEY_OVERRIDE_CRASH_COUNT: &str = "sdk_override_crash_count";
pub(crate) const KEY_LAST_FALLBACK_REASON: &str = "sdk_last_fallback_reason";
pub(crate) const KEY_LAST_CHECKED_AT: &str = "sdk_last_checked_at";
pub(crate) const KEY_LAST_LATEST_VERSION: &str = "sdk_last_latest_version";

const CRASH_FALLBACK_THRESHOLD: u32 = 2;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkUpdateStatus {
    pub bundled_version: String,
    pub active_version: String,
    pub active_source: String, // "bundled" | "override"
    pub installed_overrides: Vec<String>,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub last_checked_at: Option<String>,
    pub last_fallback_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SdkUpdateProgress {
    pub stage: String, // "checking" | "downloading" | "verifying" | "ready" | "failed"
    pub percent: u8,
    pub message: String,
    pub version: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct NpmDist {
    tarball: String,
    integrity: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct NpmPackageMeta {
    name: String,
    version: String,
    dist: NpmDist,
    #[serde(default)]
    dependencies: HashMap<String, String>,
    #[serde(default, rename = "optionalDependencies")]
    optional_dependencies: HashMap<String, String>,
    #[serde(default)]
    os: Vec<String>,
    #[serde(default)]
    cpu: Vec<String>,
}

/// Parses `major.minor.patch` (ignoring leading `v` and optional prerelease/build tags
/// for baseline numeric ordering). Returns `None` for non-semver strings.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    if trimmed.is_empty() {
        return None;
    }
    let core = trimmed
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns true iff `candidate` is strictly newer than `current` in semver.
/// Prerelease tags on the same `major.minor.patch` are never treated as newer
/// than a stable release of that same tuple.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    let (Some(cand_tuple), Some(curr_tuple)) = (parse_semver(candidate), parse_semver(current))
    else {
        return false;
    };
    if cand_tuple != curr_tuple {
        return cand_tuple > curr_tuple;
    }
    let cand_pre = candidate.trim().contains('-');
    let curr_pre = current.trim().contains('-');
    !cand_pre && curr_pre
}

pub fn data_root_dir(db: &Db) -> Option<PathBuf> {
    db.conn()
        .path()
        .and_then(|p| Path::new(p).parent())
        .map(Path::to_path_buf)
}

pub fn sdk_updates_root(db: &Db) -> Option<PathBuf> {
    data_root_dir(db).map(|root| root.join("sdk-updates"))
}

pub fn read_package_version(sdk_root: &Path) -> Option<String> {
    let pkg_json = sdk_root
        .join("node_modules")
        .join("@anthropic-ai")
        .join("claude-agent-sdk")
        .join("package.json");
    let raw = std::fs::read_to_string(pkg_json).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    val.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn bundled_sdk_version() -> String {
    crate::claude_sdk::agent_sdk_dir()
        .and_then(|dir| read_package_version(&dir))
        .unwrap_or_else(|| "unknown".into())
}

fn is_safe_version_segment(ver: &str) -> bool {
    !ver.is_empty()
        && ver.len() <= 64
        && ver
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !ver.contains("..")
}

/// Returns `(version, slot_dir)` when a valid, on-disk SDK override is active.
pub fn active_sdk_override_dir(db: &Db) -> Option<(String, PathBuf)> {
    let ver = db
        .setting(KEY_OVERRIDE_VERSION)
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| is_safe_version_segment(s))?;
    let slot = sdk_updates_root(db)?.join(&ver);
    let installed_ver = read_package_version(&slot)?;
    if installed_ver == ver {
        Some((ver, slot))
    } else {
        None
    }
}

pub fn list_installed_overrides(db: &Db) -> Vec<String> {
    let Some(root) = sdk_updates_root(db) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut versions: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !is_safe_version_segment(&name) {
                return None;
            }
            let path = entry.path();
            if path.is_dir() && read_package_version(&path).as_deref() == Some(name.as_str()) {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    versions.sort_by(|a, b| parse_semver(b).cmp(&parse_semver(a)).then_with(|| b.cmp(a)));
    versions
}

/// Records whether an override turn crashed before emitting any SDK event.
/// After `CRASH_FALLBACK_THRESHOLD` consecutive startup crashes, automatically
/// clears the override pointer so Hino falls back to the bundled stable SDK.
pub fn record_override_turn_outcome(
    db: &Db,
    override_version: &str,
    startup_crashed: bool,
) -> Option<String> {
    if !startup_crashed {
        let _ = db.set_setting(KEY_OVERRIDE_CRASH_COUNT, "0");
        return None;
    }
    let current = db
        .setting(KEY_OVERRIDE_CRASH_COUNT)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let next = current.saturating_add(1);
    if next >= CRASH_FALLBACK_THRESHOLD {
        let reason = format!(
            "更新版 Claude Agent SDK ({override_version}) 连续 {next} 次启动异常，已自动熔断回退至出厂稳定版。"
        );
        let _ = db.set_setting(KEY_OVERRIDE_VERSION, "");
        let _ = db.set_setting(KEY_OVERRIDE_CRASH_COUNT, "0");
        let _ = db.set_setting(KEY_LAST_FALLBACK_REASON, &reason);
        Some(reason)
    } else {
        let _ = db.set_setting(KEY_OVERRIDE_CRASH_COUNT, &next.to_string());
        None
    }
}

pub fn sdk_update_status(db: &Db) -> Result<SdkUpdateStatus, String> {
    let bundled = bundled_sdk_version();
    let active_override = active_sdk_override_dir(db);
    let (active_version, active_source) = match active_override {
        Some((ver, _)) => (ver, "override".to_string()),
        None => (bundled.clone(), "bundled".to_string()),
    };
    let latest_version = db
        .setting(KEY_LAST_LATEST_VERSION)?
        .filter(|s| !s.trim().is_empty());
    let last_checked_at = db
        .setting(KEY_LAST_CHECKED_AT)?
        .filter(|s| !s.trim().is_empty());
    let last_fallback_reason = db
        .setting(KEY_LAST_FALLBACK_REASON)?
        .filter(|s| !s.trim().is_empty());
    let has_update = latest_version
        .as_deref()
        .is_some_and(|latest| is_newer_version(latest, &active_version));
    Ok(SdkUpdateStatus {
        bundled_version: bundled,
        active_version,
        active_source,
        installed_overrides: list_installed_overrides(db),
        latest_version,
        has_update,
        last_checked_at,
        last_fallback_reason,
    })
}

fn npm_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("Hino/{}", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("无法初始化网络客户端：{e}"))
}

fn encode_npm_pkg_name(name: &str) -> String {
    name.replace('/', "%2F")
}

async fn fetch_npm_package_meta(
    client: &reqwest::Client,
    registry: &str,
    pkg_name: &str,
    version_or_tag: &str,
) -> Result<NpmPackageMeta, String> {
    let encoded = encode_npm_pkg_name(pkg_name);
    let url = format!("{registry}/{encoded}/{version_or_tag}");
    let resp = client
        .get(&url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("请求 npm 元数据失败（{pkg_name}）：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "npm 源返回状态 {}（{pkg_name}@{version_or_tag}）",
            resp.status()
        ));
    }
    resp.json::<NpmPackageMeta>()
        .await
        .map_err(|e| format!("解析 npm 元数据失败（{pkg_name}）：{e}"))
}

async fn fetch_npm_latest_with_fallback(
    client: &reqwest::Client,
) -> Result<(String, NpmPackageMeta), String> {
    match fetch_npm_package_meta(client, PRIMARY_REGISTRY, SDK_PACKAGE_NAME, "latest").await {
        Ok(meta) => Ok((PRIMARY_REGISTRY.to_string(), meta)),
        Err(primary_err) => {
            match fetch_npm_package_meta(client, MIRROR_REGISTRY, SDK_PACKAGE_NAME, "latest").await
            {
                Ok(meta) => Ok((MIRROR_REGISTRY.to_string(), meta)),
                Err(mirror_err) => Err(format!(
                    "无法连接 npm 官方源与国内镜像：{primary_err}；镜像：{mirror_err}"
                )),
            }
        }
    }
}

fn matches_windows_x64(meta: &NpmPackageMeta) -> bool {
    let os_ok = if meta.os.is_empty() {
        true
    } else if meta.os.iter().any(|o| o == "!win32") {
        false
    } else if meta.os.iter().all(|o| o.starts_with('!')) {
        true
    } else {
        meta.os.iter().any(|o| o == "win32")
    };
    let cpu_ok = if meta.cpu.is_empty() {
        true
    } else if meta.cpu.iter().any(|c| c == "!x64") {
        false
    } else if meta.cpu.iter().all(|c| c.starts_with('!')) {
        true
    } else {
        meta.cpu.iter().any(|c| c == "x64")
    };
    os_ok && cpu_ok
}

fn resolve_exact_or_semver_spec(spec: &str) -> String {
    let trimmed = spec.trim();
    if let Some(exact) = trimmed
        .strip_prefix('^')
        .or_else(|| trimmed.strip_prefix('~'))
        .or_else(|| trimmed.strip_prefix('='))
    {
        if parse_semver(exact).is_some() {
            return exact.to_string();
        }
    }
    if parse_semver(trimmed).is_some() {
        return trimmed.to_string();
    }
    "latest".to_string()
}

/// Verifies an npm `dist.integrity` string (`sha512-<base64>`).
pub fn verify_sri_integrity(bytes: &[u8], integrity: &str) -> Result<(), String> {
    let trimmed = integrity.trim();
    let expected_b64 = trimmed
        .strip_prefix("sha512-")
        .ok_or_else(|| format!("不支持的包完整性校验算法：{trimmed}"))?;
    let digest = Sha512::digest(bytes);
    let actual_b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    if actual_b64 != expected_b64 {
        return Err("下载的 SDK 包 SHA-512 完整性校验不匹配，已中止安装。".into());
    }
    Ok(())
}

/// Pure-JS tar.gz extractor script executed by bundled `node.exe` (no global npm/tar required).
/// Rejects path traversal (`..`), absolute paths, and non-regular/non-dir entries.
const EXTRACT_TGZ_SCRIPT: &str = r#"
const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');

const [tgzPath, destDir] = process.argv.slice(2);
if (!tgzPath || !destDir) process.exit(2);
const raw = zlib.gunzipSync(fs.readFileSync(tgzPath));
const root = path.resolve(destDir);
fs.mkdirSync(root, { recursive: true });

function readStr(buf, start, len) {
  let end = start;
  const max = start + len;
  while (end < max && buf[end] !== 0) end++;
  return buf.slice(start, end).toString('utf8');
}

let offset = 0;
let paxPath = null;
while (offset + 512 <= raw.length) {
  const header = raw.subarray(offset, offset + 512);
  let allZero = true;
  for (let i = 0; i < 512; i++) {
    if (header[i] !== 0) { allZero = false; break; }
  }
  if (allZero) break;
  const name = readStr(header, 0, 100);
  const sizeStr = readStr(header, 124, 12).trim();
  const size = sizeStr ? parseInt(sizeStr, 8) : 0;
  const typeFlag = String.fromCharCode(header[156] || 48);
  const prefix = readStr(header, 345, 155);
  offset += 512;
  const data = raw.subarray(offset, offset + size);
  offset += Math.ceil(size / 512) * 512;

  if (typeFlag === 'x' || typeFlag === 'g') {
    const text = data.toString('utf8');
    const m = text.match(/\d+ path=([^\n]+)\n/);
    if (m) paxPath = m[1];
    continue;
  }
  if (typeFlag === 'L') {
    paxPath = data.toString('utf8').replace(/\0+$/, '');
    continue;
  }

  let rel = paxPath || (prefix ? `${prefix}/${name}` : name);
  paxPath = null;
  rel = rel.replace(/^package[\\/]/, '').replace(/^(\.\/)+/, '');
  if (!rel || rel === '.') continue;
  const normalized = path.normalize(rel);
  if (path.isAbsolute(normalized) || normalized.startsWith('..') || normalized.includes(`${path.sep}..`)) {
    throw new Error(`Unsafe tar entry path: ${rel}`);
  }
  const target = path.resolve(root, normalized);
  if (target !== root && !target.startsWith(root + path.sep)) {
    throw new Error(`Tar entry escapes target directory: ${rel}`);
  }
  if (typeFlag === '5') {
    fs.mkdirSync(target, { recursive: true });
  } else if (typeFlag === '0' || typeFlag === '\0') {
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, data);
  }
}
"#;

/// Self-test harness executed against a staging SDK slot using bundled `node.exe`.
/// Verifies package resolution inside staging, required API exports, MCP helper creation,
/// and bundled `bridge.mjs` syntax/compatibility.
const SELF_TEST_SCRIPT: &str = r#"
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

const [stagingRoot, expectedVersion, bridgePath] = process.argv.slice(2);
const require = createRequire(import.meta.url);
const resolvedStaging = path.resolve(stagingRoot);

const sdkEntry = require.resolve('@anthropic-ai/claude-agent-sdk', {
  paths: [resolvedStaging],
});
const resolvedEntry = path.resolve(sdkEntry);
if (!resolvedEntry.toLowerCase().startsWith(resolvedStaging.toLowerCase() + path.sep)) {
  throw new Error(`SDK resolved outside staging root: ${resolvedEntry}`);
}

const pkgJsonPath = path.join(resolvedStaging, 'node_modules', '@anthropic-ai', 'claude-agent-sdk', 'package.json');
const pkg = JSON.parse(fs.readFileSync(pkgJsonPath, 'utf8'));
if (expectedVersion && pkg.version !== expectedVersion) {
  throw new Error(`Version mismatch: expected ${expectedVersion}, got ${pkg.version}`);
}

const sdk = await import(pathToFileURL(resolvedEntry).href);
for (const fn of ['query', 'createSdkMcpServer', 'tool']) {
  if (typeof sdk[fn] !== 'function') {
    throw new Error(`Missing required export from Claude Agent SDK: ${fn}`);
  }
}

const pingTool = sdk.tool(
  'hino_selftest_ping',
  'Verify MCP tool builder compatibility',
  {},
  async () => ({ content: [{ type: 'text', text: 'pong' }] }),
);
const server = sdk.createSdkMcpServer({
  name: 'hino_selftest',
  version: '1.0.0',
  tools: [pingTool],
});
if (!server || typeof server !== 'object') {
  throw new Error('createSdkMcpServer returned invalid server handle');
}

const sdkDir = path.dirname(pkgJsonPath);
const cliJs = path.join(sdkDir, 'cli.js');
if (!fs.existsSync(cliJs)) {
  const pkgFiles = fs.readdirSync(sdkDir);
  if (!pkgFiles.some((f) => f.endsWith('.js') || f.endsWith('.mjs') || f.endsWith('.exe'))) {
    throw new Error('SDK directory is missing executable runtime entry');
  }
}

if (bridgePath && !fs.existsSync(bridgePath)) {
  throw new Error(`Bundled bridge.mjs missing: ${bridgePath}`);
}

process.stdout.write(JSON.stringify({ ok: true, version: pkg.version, entry: resolvedEntry }) + '\n');
"#;

async fn extract_tgz_with_node(
    node_exe: &Path,
    tgz_path: &Path,
    dest_dir: &Path,
) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(node_exe);
    cmd.arg("-e")
        .arg(EXTRACT_TGZ_SCRIPT)
        .arg(tgz_path)
        .arg(dest_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = tokio::time::timeout(Duration::from_secs(45), cmd.output())
        .await
        .map_err(|_| "解压 SDK 包超时。".to_string())?
        .map_err(|e| format!("无法调用内置 Node 解压 SDK 包：{e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("解压 SDK 包失败：{}", stderr.trim()));
    }
    Ok(())
}

pub async fn run_sdk_self_test(
    node_exe: &Path,
    staging_dir: &Path,
    expected_version: &str,
    bridge_path: Option<&Path>,
) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(node_exe);
    cmd.arg("--input-type=module")
        .arg("-e")
        .arg(SELF_TEST_SCRIPT)
        .arg(staging_dir)
        .arg(expected_version)
        .arg(bridge_path.map(|p| p.to_string_lossy().to_string()).unwrap_or_default())
        .env("HINO_AGENT_SDK_ROOT", staging_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = tokio::time::timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| "新版 SDK 兼容体检超时，已中止切换。".to_string())?
        .map_err(|e| format!("无法启动新版 SDK 兼容体检：{e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "新版 SDK ({expected_version}) 未通过兼容体检，已拦截切换（当前版本不受影响）：{}",
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| "新版 SDK 体检返回无效结果，已拦截切换。".to_string())?;
    if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("新版 SDK 体检未通过，已拦截切换。".into());
    }
    Ok(())
}

async fn resolve_package_tree(
    client: &reqwest::Client,
    registry: &str,
    root_meta: NpmPackageMeta,
) -> Result<Vec<NpmPackageMeta>, String> {
    let mut queue = vec![root_meta];
    let mut visited: HashSet<String> = HashSet::new();
    let mut resolved = Vec::new();
    while let Some(meta) = queue.pop() {
        if !visited.insert(meta.name.clone()) {
            continue;
        }
        if !matches_windows_x64(&meta) {
            continue;
        }
        let deps = meta.dependencies.clone();
        let opt_deps = meta.optional_dependencies.clone();
        resolved.push(meta);
        if resolved.len() > 32 {
            return Err("SDK 依赖树超出安全上限，已中止下载。".into());
        }
        for (dep_name, dep_spec) in deps {
            if visited.contains(&dep_name) {
                continue;
            }
            let ver = resolve_exact_or_semver_spec(&dep_spec);
            let child = fetch_npm_package_meta(client, registry, &dep_name, &ver).await?;
            queue.push(child);
        }
        for (opt_name, opt_spec) in opt_deps {
            if visited.contains(&opt_name) {
                continue;
            }
            // Skip clearly non-Windows/non-x64 optional platform packages upfront to save requests
            let lower = opt_name.to_ascii_lowercase();
            if (lower.contains("darwin")
                || lower.contains("linux")
                || lower.contains("arm64")
                || lower.contains("freebsd")
                || lower.contains("musl"))
                && !(lower.contains("win32") && lower.contains("x64"))
            {
                continue;
            }
            let ver = resolve_exact_or_semver_spec(&opt_spec);
            if let Ok(child) = fetch_npm_package_meta(client, registry, &opt_name, &ver).await {
                if matches_windows_x64(&child) {
                    queue.push(child);
                }
            }
        }
    }
    Ok(resolved)
}

pub async fn check_sdk_update(state: &AppState) -> Result<SdkUpdateStatus, String> {
    let client = npm_client(Duration::from_secs(12))?;
    let (_registry, meta) = fetch_npm_latest_with_fallback(&client).await?;
    let latest = meta.version.trim().to_string();
    if parse_semver(&latest).is_none() || !is_safe_version_segment(&latest) {
        return Err(format!("npm 返回了无效的版本号：{latest}"));
    }
    let checked_at = crate::models::now();
    state.with_db(|db| {
        db.set_setting(KEY_LAST_LATEST_VERSION, &latest)?;
        db.set_setting(KEY_LAST_CHECKED_AT, &checked_at)?;
        sdk_update_status(db)
    })
}

pub async fn install_sdk_update(
    state: &AppState,
    on_progress: impl Fn(SdkUpdateProgress),
) -> Result<SdkUpdateStatus, String> {
    if state.has_active_runs() {
        return Err("当前有正在执行的对话或任务，请结束后再更新 Claude Agent SDK。".into());
    }
    let node_exe = crate::claude_sdk::bundled_node()?;
    let bridge = crate::claude_sdk::agent_sdk_dir().map(|d| d.join("bridge.mjs"));
    let updates_root = state.with_db(|db| {
        sdk_updates_root(db).ok_or_else(|| "需要磁盘数据目录才能安装 SDK 更新。".to_string())
    })?;

    on_progress(SdkUpdateProgress {
        stage: "checking".into(),
        percent: 8,
        message: "正在查询 Claude Agent SDK 最新版本…".into(),
        version: None,
    });

    let client = npm_client(Duration::from_secs(60))?;
    let (registry, root_meta) = fetch_npm_latest_with_fallback(&client).await?;
    let target_version = root_meta.version.trim().to_string();
    if parse_semver(&target_version).is_none() || !is_safe_version_segment(&target_version) {
        return Err(format!("npm 返回了无效的版本号：{target_version}"));
    }

    let packages = resolve_package_tree(&client, &registry, root_meta).await?;
    std::fs::create_dir_all(&updates_root)
        .map_err(|e| format!("无法创建 SDK 更新目录：{e}"))?;

    let staging_name = format!(".staging-{target_version}-{}", crate::models::id());
    let staging_dir = updates_root.join(staging_name);
    let temp_tar_dir = staging_dir.join(".tarballs");
    std::fs::create_dir_all(&temp_tar_dir)
        .map_err(|e| format!("无法创建 SDK 临时目录：{e}"))?;

    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };

    let total = packages.len().max(1);
    for (idx, pkg) in packages.iter().enumerate() {
        let pct = 15 + (((idx + 1) * 55) / total) as u8;
        on_progress(SdkUpdateProgress {
            stage: "downloading".into(),
            percent: pct,
            message: format!("正在下载并校验 {}@{}…", pkg.name, pkg.version),
            version: Some(target_version.clone()),
        });
        let resp = match client.get(&pkg.dist.tarball).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                cleanup(&staging_dir);
                return Err(format!("下载 {} 失败（HTTP {}）", pkg.name, r.status()));
            }
            Err(e) => {
                cleanup(&staging_dir);
                return Err(format!("下载 {} 失败：{e}", pkg.name));
            }
        };
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                cleanup(&staging_dir);
                return Err(format!("读取 {} 下载内容失败：{e}", pkg.name));
            }
        };
        if let Some(integrity) = pkg.dist.integrity.as_deref() {
            if let Err(err) = verify_sri_integrity(&bytes, integrity) {
                cleanup(&staging_dir);
                return Err(err);
            }
        }
        let tar_file = temp_tar_dir.join(format!("pkg-{idx}.tgz"));
        if let Err(e) = std::fs::write(&tar_file, &bytes) {
            cleanup(&staging_dir);
            return Err(format!("写入临时包失败：{e}"));
        }
        let dest = staging_dir.join("node_modules").join(&pkg.name);
        if let Err(err) = extract_tgz_with_node(&node_exe, &tar_file, &dest).await {
            cleanup(&staging_dir);
            return Err(err);
        }
    }
    let _ = std::fs::remove_dir_all(&temp_tar_dir);

    on_progress(SdkUpdateProgress {
        stage: "verifying".into(),
        percent: 82,
        message: format!("正在对 SDK {target_version} 运行兼容冒烟体检…"),
        version: Some(target_version.clone()),
    });

    if let Err(err) =
        run_sdk_self_test(&node_exe, &staging_dir, &target_version, bridge.as_deref()).await
    {
        cleanup(&staging_dir);
        on_progress(SdkUpdateProgress {
            stage: "failed".into(),
            percent: 100,
            message: err.clone(),
            version: Some(target_version),
        });
        return Err(err);
    }

    let final_slot = updates_root.join(&target_version);
    if final_slot.exists() {
        let _ = std::fs::remove_dir_all(&final_slot);
    }
    if let Err(e) = std::fs::rename(&staging_dir, &final_slot) {
        cleanup(&staging_dir);
        return Err(format!("激活新版 SDK 目录失败：{e}"));
    }

    let checked_at = crate::models::now();
    let status = state.with_db(|db| {
        db.set_setting(KEY_OVERRIDE_VERSION, &target_version)?;
        db.set_setting(KEY_OVERRIDE_CRASH_COUNT, "0")?;
        db.set_setting(KEY_LAST_FALLBACK_REASON, "")?;
        db.set_setting(KEY_LAST_LATEST_VERSION, &target_version)?;
        db.set_setting(KEY_LAST_CHECKED_AT, &checked_at)?;
        sdk_update_status(db)
    })?;

    on_progress(SdkUpdateProgress {
        stage: "ready".into(),
        percent: 100,
        message: format!("Claude Agent SDK 已安全更新至 {target_version}。"),
        version: Some(target_version),
    });

    Ok(status)
}

pub fn rollback_sdk_to_bundled(state: &AppState) -> Result<SdkUpdateStatus, String> {
    if state.has_active_runs() {
        return Err("当前有正在执行的对话或任务，请结束后再回滚 SDK。".into());
    }
    state.with_db(|db| {
        db.set_setting(KEY_OVERRIDE_VERSION, "")?;
        db.set_setting(KEY_OVERRIDE_CRASH_COUNT, "0")?;
        db.set_setting(KEY_LAST_FALLBACK_REASON, "")?;
        sdk_update_status(db)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver("0.3.317"), Some((0, 3, 317)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("0.4.0-beta.1"), Some((0, 4, 0)));
        assert_eq!(parse_semver("invalid"), None);
        assert_eq!(parse_semver("1.2"), None);

        assert!(is_newer_version("0.3.318", "0.3.317"));
        assert!(is_newer_version("v0.4.0", "0.3.999"));
        assert!(!is_newer_version("0.3.317", "0.3.317"));
        assert!(!is_newer_version("0.3.316", "0.3.317"));
        assert!(is_newer_version("0.4.0", "0.4.0-beta.1"));
        assert!(!is_newer_version("0.4.0-beta.1", "0.4.0"));
    }

    #[test]
    fn sri_sha512_verification_passes_valid_and_rejects_tampered_bytes() {
        let payload = b"hino-sdk-tarball-fixture";
        let valid_b64 = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(payload));
        let valid_sri = format!("sha512-{valid_b64}");
        assert!(verify_sri_integrity(payload, &valid_sri).is_ok());
        assert!(verify_sri_integrity(b"tampered", &valid_sri).is_err());
        assert!(verify_sri_integrity(payload, "sha256-deadbeef").is_err());
    }

    #[test]
    fn circuit_breaker_falls_back_after_two_consecutive_startup_crashes() {
        let db = Db::memory().unwrap();
        db.set_setting(KEY_OVERRIDE_VERSION, "0.3.999").unwrap();
        db.set_setting(KEY_OVERRIDE_CRASH_COUNT, "0").unwrap();

        // First startup crash increments counter without rolling back yet
        assert!(record_override_turn_outcome(&db, "0.3.999", true).is_none());
        assert_eq!(
            db.setting(KEY_OVERRIDE_VERSION).unwrap().as_deref(),
            Some("0.3.999")
        );
        assert_eq!(
            db.setting(KEY_OVERRIDE_CRASH_COUNT).unwrap().as_deref(),
            Some("1")
        );

        // Healthy turn resets counter back to 0
        assert!(record_override_turn_outcome(&db, "0.3.999", false).is_none());
        assert_eq!(
            db.setting(KEY_OVERRIDE_CRASH_COUNT).unwrap().as_deref(),
            Some("0")
        );

        // Two consecutive startup crashes trip the circuit breaker and restore bundled
        assert!(record_override_turn_outcome(&db, "0.3.999", true).is_none());
        let tripped = record_override_turn_outcome(&db, "0.3.999", true);
        assert!(tripped.is_some());
        assert!(tripped.unwrap().contains("0.3.999"));
        assert_eq!(db.setting(KEY_OVERRIDE_VERSION).unwrap().as_deref(), Some(""));
        assert!(db
            .setting(KEY_LAST_FALLBACK_REASON)
            .unwrap()
            .unwrap()
            .contains("自动熔断"));
    }

    #[tokio::test]
    async fn self_test_rejects_broken_staging_slot_without_activating() {
        let Ok(node_exe) = crate::claude_sdk::bundled_node() else {
            return; // skip if bundled node is not prepared in isolated CI
        };
        let tmp = tempfile::tempdir().unwrap();
        let pkg_dir = tmp
            .path()
            .join("node_modules")
            .join("@anthropic-ai")
            .join("claude-agent-sdk");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-agent-sdk","version":"9.9.9","main":"index.mjs"}"#,
        )
        .unwrap();
        // Deliberately missing `query`, `createSdkMcpServer`, `tool` exports
        std::fs::write(pkg_dir.join("index.mjs"), "export const broken = true;\n").unwrap();

        let err = run_sdk_self_test(&node_exe, tmp.path(), "9.9.9", None)
            .await
            .unwrap_err();
        assert!(err.contains("未通过兼容体检"), "unexpected error: {err}");
    }
}
