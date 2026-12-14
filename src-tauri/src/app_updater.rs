//! Stage F.2: Hino desktop app GitHub Releases version checker and lossless
//! Windows NSIS updater.
//!
//! Design invariants:
//! - User data (`chat.sqlite`, `baishou`, `attachments`, DPAPI secrets) lives in
//!   `%LOCALAPPDATA%\hino-ai-chat` and is never deleted or overwritten during upgrade.
//! - Downloads strictly enforce HTTPS + allowlisted GitHub domains or an explicitly
//!   configured HTTPS mirror origin, verify SHA-256 when provided in the release,
//!   and reject installer launch while active Agent turns are running.

use crate::chat::AppState;
use crate::db::Db;
use crate::sdk_updater::{data_root_dir, is_newer_version, parse_semver};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use url::Url;

pub(crate) const KEY_GITHUB_REPO: &str = "app_update_github_repo";
pub(crate) const KEY_MIRROR_PREFIX: &str = "app_update_mirror_prefix";
pub(crate) const KEY_AUTO_CHECK: &str = "app_update_auto_check";
pub(crate) const KEY_LAST_APP_CHECK_AT: &str = "app_update_last_checked_at";

pub const DEFAULT_GITHUB_REPO: &str = "Hikaru232572/hino-ai-chat";

const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "raw.githubusercontent.com",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateConfig {
    pub github_repo: String,
    pub mirror_prefix: String,
    pub auto_check_on_start: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheckResult {
    pub state: String, // "unconfigured" | "upToDate" | "updateAvailable"
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub sha256: Option<String>,
    pub checked_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateDownloadProgress {
    pub stage: String, // "downloading" | "verifying" | "launching" | "failed"
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<GitHubAsset>,
}

pub fn validate_github_repo(raw: &str) -> Result<String, String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("http://github.com/")
        .trim_end_matches(".git")
        .trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let mut parts = trimmed.split('/');
    let owner = parts.next().unwrap_or("");
    let repo = parts.next().unwrap_or("");
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return Err("GitHub 仓库格式应为 owner/repo（例如 hikaru/hino-ai-chat）。".into());
    }
    let valid_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !s.contains("..")
    };
    if !valid_part(owner) || !valid_part(repo) {
        return Err("GitHub 仓库名称包含非法字符。".into());
    }
    Ok(format!("{owner}/{repo}"))
}

pub fn validate_mirror_prefix(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let parsed = Url::parse(trimmed)
        .map_err(|_| "下载镜像前缀必须是有效的 HTTPS 地址（例如 https://gh-proxy.com/）。".to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("下载镜像前缀必须使用 HTTPS 且不能包含内嵌凭据。".into());
    }
    let normalized = if trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}/")
    };
    Ok(normalized)
}

pub fn load_app_update_config(db: &Db) -> Result<AppUpdateConfig, String> {
    let github_repo = db
        .setting(KEY_GITHUB_REPO)?
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string());
    let mirror_prefix = db.setting(KEY_MIRROR_PREFIX)?.unwrap_or_default();
    let auto_check_on_start = db
        .setting(KEY_AUTO_CHECK)?
        .map(|v| v != "false" && v != "0")
        .unwrap_or(true);
    Ok(AppUpdateConfig {
        github_repo,
        mirror_prefix,
        auto_check_on_start,
    })
}

pub fn save_app_update_config(
    db: &Db,
    input: AppUpdateConfig,
) -> Result<AppUpdateConfig, String> {
    let github_repo = validate_github_repo(&input.github_repo)?;
    let mirror_prefix = validate_mirror_prefix(&input.mirror_prefix)?;
    db.set_setting(KEY_GITHUB_REPO, &github_repo)?;
    db.set_setting(KEY_MIRROR_PREFIX, &mirror_prefix)?;
    db.set_setting(
        KEY_AUTO_CHECK,
        if input.auto_check_on_start {
            "true"
        } else {
            "false"
        },
    )?;
    Ok(AppUpdateConfig {
        github_repo,
        mirror_prefix,
        auto_check_on_start: input.auto_check_on_start,
    })
}

pub fn select_windows_installer_asset(assets: &[GitHubAsset]) -> Option<&GitHubAsset> {
    assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with("x64-setup.exe") || (l.contains("x64") && l.ends_with("setup.exe"))
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with("setup.exe"))
        })
        .or_else(|| {
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
        })
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target_lower = asset_name.to_ascii_lowercase();
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut tokens = trimmed.split_whitespace();
        let Some(first) = tokens.next() else {
            continue;
        };
        let candidate = first.strip_prefix("sha256:").unwrap_or(first);
        if candidate.len() == 64 && candidate.chars().all(|c| c.is_ascii_hexdigit()) {
            let rest = trimmed[first.len()..].trim().trim_start_matches('*');
            if rest.is_empty() || rest.to_ascii_lowercase().ends_with(&target_lower) {
                return Some(candidate.to_ascii_lowercase());
            }
        }
    }
    None
}

pub fn validate_download_url(raw_url: &str, mirror_prefix: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    let parsed = Url::parse(trimmed).map_err(|_| "安装包下载地址格式无效。".to_string())?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("只允许通过 HTTPS 安全链接下载更新安装包。".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "下载地址缺少主机名。".to_string())?
        .to_ascii_lowercase();
    let allowed_github = ALLOWED_GITHUB_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    let allowed_mirror = !mirror_prefix.trim().is_empty()
        && Url::parse(mirror_prefix.trim())
            .ok()
            .and_then(|m| m.host_str().map(|s| s.to_ascii_lowercase()))
            .is_some_and(|m_host| m_host == host);
    if !allowed_github && !allowed_mirror {
        return Err(format!(
            "拒绝从非受信任来源下载更新：{host}（仅允许 GitHub 官方域名或已配置的 HTTPS 镜像）。"
        ));
    }
    Ok(trimmed.to_string())
}

fn apply_mirror(url: &str, mirror_prefix: &str) -> String {
    let prefix = mirror_prefix.trim();
    if prefix.is_empty() {
        return url.to_string();
    }
    if url.starts_with(prefix) {
        return url.to_string();
    }
    format!("{prefix}{url}")
}

fn validate_installer_filename(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > 160
        || trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || trimmed.contains("..")
        || !trimmed.to_ascii_lowercase().ends_with(".exe")
    {
        return Err("安装包文件名无效，仅支持安全的 Windows .exe 安装程序。".into());
    }
    Ok(trimmed.to_string())
}

fn github_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("Hino/{}", env!("CARGO_PKG_VERSION")))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("无法初始化更新客户端：{e}"))
}

pub fn normalize_release_to_result(
    release: &GitHubRelease,
    current_version: &str,
    mirror_prefix: &str,
    sha256: Option<String>,
    checked_at: String,
) -> AppUpdateCheckResult {
    let latest_ver = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();
    let has_update = is_newer_version(&latest_ver, current_version);
    let installer = select_windows_installer_asset(&release.assets);
    let asset_sha256 = sha256.or_else(|| {
        installer
            .and_then(|a| a.digest.as_deref())
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
            .map(|h| h.to_ascii_lowercase())
    });
    AppUpdateCheckResult {
        state: if has_update {
            "updateAvailable".into()
        } else {
            "upToDate".into()
        },
        current_version: current_version.to_string(),
        latest_version: Some(latest_ver),
        release_name: release
            .name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some(release.tag_name.clone())),
        release_notes: release.body.clone().filter(|s| !s.trim().is_empty()),
        published_at: release.published_at.clone(),
        release_url: Some(release.html_url.clone()),
        asset_name: installer.map(|a| a.name.clone()),
        asset_url: installer.map(|a| apply_mirror(&a.browser_download_url, mirror_prefix)),
        asset_size: installer.map(|a| a.size),
        sha256: asset_sha256,
        checked_at: Some(checked_at),
    }
}

pub async fn check_app_update(state: &AppState) -> Result<AppUpdateCheckResult, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let cfg = state.with_db(load_app_update_config)?;
    if cfg.github_repo.trim().is_empty() {
        return Ok(AppUpdateCheckResult {
            state: "unconfigured".into(),
            current_version,
            latest_version: None,
            release_name: None,
            release_notes: None,
            published_at: None,
            release_url: None,
            asset_name: None,
            asset_url: None,
            asset_size: None,
            sha256: None,
            checked_at: None,
        });
    }

    let client = github_client(Duration::from_secs(15))?;
    let api_url = format!(
        "https://api.github.com/repos/{}/releases/latest",
        cfg.github_repo
    );
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("无法连接 GitHub 检查新版本：{e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!(
            "未在 GitHub 仓库 {} 找到已发布的 Release（请确认仓库为公开且已发布至少一个 Release）。",
            cfg.github_repo
        ));
    }
    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回异常状态：{}", resp.status()));
    }
    let release = resp
        .json::<GitHubRelease>()
        .await
        .map_err(|e| format!("解析 GitHub Release 数据失败：{e}"))?;
    if parse_semver(&release.tag_name).is_none() {
        return Err(format!(
            "最新 Release 标签 `{}` 不是标准语义化版本号（如 v0.4.1）。",
            release.tag_name
        ));
    }

    let mut sha256: Option<String> = None;
    if let Some(installer) = select_windows_installer_asset(&release.assets) {
        let checksum_asset = release.assets.iter().find(|a| {
            let l = a.name.to_ascii_lowercase();
            l == "sha256sums.txt"
                || l == "sha256sums"
                || l == format!("{}.sha256", installer.name.to_ascii_lowercase())
        });
        if let Some(sum_asset) = checksum_asset {
            let sum_url = apply_mirror(&sum_asset.browser_download_url, &cfg.mirror_prefix);
            if let Ok(r) = client.get(&sum_url).send().await {
                if r.status().is_success() {
                    if let Ok(text) = r.text().await {
                        sha256 = parse_sha256_for_asset(&text, &installer.name);
                    }
                }
            }
        }
    }

    let checked_at = crate::models::now();
    let _ = state.with_db(|db| db.set_setting(KEY_LAST_APP_CHECK_AT, &checked_at));
    Ok(normalize_release_to_result(
        &release,
        &current_version,
        &cfg.mirror_prefix,
        sha256,
        checked_at,
    ))
}

pub fn verify_sha256_hex(actual_hex: &str, expected_hex: &str) -> Result<(), String> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("发布说明中的 SHA-256 校验值格式无效。".into());
    }
    if actual_hex.to_ascii_lowercase() != expected {
        return Err("下载的安装包 SHA-256 校验不匹配，文件可能已损坏，已阻止安装。".into());
    }
    Ok(())
}

pub async fn download_and_install_app_update(
    app: &tauri::AppHandle,
    state: &AppState,
    asset_url: String,
    asset_name: String,
    expected_sha256: Option<String>,
    version: String,
    on_progress: impl Fn(AppUpdateDownloadProgress),
) -> Result<String, String> {
    if state.has_active_runs() {
        return Err("当前有正在执行的对话或任务，请结束后再安装更新。".into());
    }
    let cfg = state.with_db(load_app_update_config)?;
    let safe_url = validate_download_url(&asset_url, &cfg.mirror_prefix)?;
    let safe_name = validate_installer_filename(&asset_name)?;
    let safe_ver = version
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V');
    if parse_semver(safe_ver).is_none() {
        return Err("目标版本号无效。".into());
    }

    let updates_dir: PathBuf = state.with_db(|db| {
        data_root_dir(db)
            .map(|r| r.join("updates").join(safe_ver))
            .ok_or_else(|| "需要磁盘数据目录才能下载更新安装包。".to_string())
    })?;
    tokio::fs::create_dir_all(&updates_dir)
        .await
        .map_err(|e| format!("无法创建更新下载目录：{e}"))?;

    let part_path = updates_dir.join(format!("{safe_name}.part"));
    let final_path = updates_dir.join(&safe_name);

    on_progress(AppUpdateDownloadProgress {
        stage: "downloading".into(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 0,
        message: format!("正在连接下载 {safe_name}…"),
    });

    let client = github_client(Duration::from_secs(600))?;
    let resp = client
        .get(&safe_url)
        .send()
        .await
        .map_err(|e| format!("下载更新安装包失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载更新安装包失败（HTTP {}）。", resp.status()));
    }

    let total_bytes = resp.content_length();
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("无法创建临时安装包文件：{e}"))?;
    let mut stream = resp.bytes_stream();
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_pct: u8 = 0;

    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(format!("下载中断：{e}"));
            }
        };
        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!("写入安装包文件失败：{e}"));
        }
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        let pct = total_bytes
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
            .unwrap_or(0);
        if pct >= last_pct.saturating_add(2) || downloaded == total_bytes.unwrap_or(0) {
            last_pct = pct;
            on_progress(AppUpdateDownloadProgress {
                stage: "downloading".into(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent: pct,
                message: format!("正在下载 {safe_name}…"),
            });
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("刷新安装包文件失败：{e}"))?;
    drop(file);

    on_progress(AppUpdateDownloadProgress {
        stage: "verifying".into(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 99,
        message: "正在校验安装包完整性…".into(),
    });

    let actual_hex = format!("{:x}", hasher.finalize());
    if let Some(expected) = expected_sha256.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Err(err) = verify_sha256_hex(&actual_hex, expected) {
            let _ = tokio::fs::remove_file(&part_path).await;
            on_progress(AppUpdateDownloadProgress {
                stage: "failed".into(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent: 100,
                message: err.clone(),
            });
            return Err(err);
        }
    }

    if final_path.exists() {
        let _ = tokio::fs::remove_file(&final_path).await;
    }
    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| format!("保存安装包失败：{e}"))?;

    on_progress(AppUpdateDownloadProgress {
        stage: "launching".into(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 100,
        message: "安装包已就绪，正在启动升级向导（您的聊天记录与记忆会完整保留）…".into(),
    });

    std::process::Command::new(&final_path)
        .spawn()
        .map_err(|e| format!("无法启动安装程序：{e}"))?;

    // Exit gracefully shortly after spawning the NSIS installer so the executable
    // file lock is released cleanly while user data remains completely untouched.
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        handle.exit(0);
    });

    Ok(final_path.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_github_repo_and_mirror_prefix_strictly() {
        assert_eq!(
            validate_github_repo("hikaru/hino-ai-chat").unwrap(),
            "hikaru/hino-ai-chat"
        );
        assert_eq!(
            validate_github_repo("https://github.com/hikaru/hino-ai-chat.git").unwrap(),
            "hikaru/hino-ai-chat"
        );
        assert_eq!(validate_github_repo("   ").unwrap(), "");
        assert!(validate_github_repo("only-owner").is_err());
        assert!(validate_github_repo("a/b/c").is_err());
        assert!(validate_github_repo("a/..").is_err());

        assert_eq!(
            validate_mirror_prefix("https://gh-proxy.com").unwrap(),
            "https://gh-proxy.com/"
        );
        assert_eq!(validate_mirror_prefix("").unwrap(), "");
        assert!(validate_mirror_prefix("http://insecure.example.com").is_err());
        assert!(validate_mirror_prefix("https://user:pass@example.com").is_err());
    }

    #[test]
    fn selects_windows_x64_nsis_installer_and_parses_sha256_sums() {
        let release = GitHubRelease {
            tag_name: "v0.5.0".into(),
            name: Some("Hino V2.1".into()),
            body: Some("New features".into()),
            published_at: Some("2026-12-20T00:00:00Z".into()),
            html_url: "https://github.com/hikaru/hino-ai-chat/releases/tag/v0.5.0".into(),
            assets: vec![
                GitHubAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url:
                        "https://github.com/hikaru/hino-ai-chat/releases/download/v0.5.0/SHA256SUMS.txt"
                            .into(),
                    size: 128,
                    digest: None,
                },
                GitHubAsset {
                    name: "hino AI Chat_0.5.0_x64-setup.exe".into(),
                    browser_download_url:
                        "https://github.com/hikaru/hino-ai-chat/releases/download/v0.5.0/hino%20AI%20Chat_0.5.0_x64-setup.exe"
                            .into(),
                    size: 380_000_000,
                    digest: None,
                },
            ],
        };
        let asset = select_windows_installer_asset(&release.assets).unwrap();
        assert_eq!(asset.name, "hino AI Chat_0.5.0_x64-setup.exe");

        let hash = "a".repeat(64);
        let sums = format!("{hash}  hino AI Chat_0.5.0_x64-setup.exe\n");
        assert_eq!(
            parse_sha256_for_asset(&sums, &asset.name).as_deref(),
            Some(hash.as_str())
        );

        let result = normalize_release_to_result(
            &release,
            "0.4.0",
            "https://gh-proxy.com/",
            Some(hash.clone()),
            "2026-12-20T01:00:00Z".into(),
        );
        assert_eq!(result.state, "updateAvailable");
        assert_eq!(result.latest_version.as_deref(), Some("0.5.0"));
        assert!(result
            .asset_url
            .as_deref()
            .unwrap()
            .starts_with("https://gh-proxy.com/https://github.com/"));
    }

    #[test]
    fn rejects_untrusted_download_origins_and_mismatched_sha256() {
        assert!(validate_download_url(
            "https://github.com/hikaru/hino/releases/download/v0.5.0/setup.exe",
            ""
        )
        .is_ok());
        assert!(validate_download_url(
            "https://evil.example.com/setup.exe",
            ""
        )
        .is_err());
        assert!(validate_download_url(
            "http://github.com/hikaru/hino/releases/download/v0.5.0/setup.exe",
            ""
        )
        .is_err());
        assert!(validate_download_url(
            "https://gh-proxy.com/https://github.com/hikaru/hino/setup.exe",
            "https://gh-proxy.com/"
        )
        .is_ok());

        let expected = "0".repeat(64);
        let actual = "1".repeat(64);
        assert!(verify_sha256_hex(&expected, &expected).is_ok());
        assert!(verify_sha256_hex(&actual, &expected).is_err());
    }
}
