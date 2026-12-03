use super::{commands::ManagedHost, HostError};
use crate::chat::AppState;
use serde::Serialize;
use tauri::State;

pub(crate) const RECALL: u8 = 1;
pub(crate) const WRITE: u8 = 2;
const ALL: u8 = RECALL | WRITE;
pub(crate) const KEY: &str = "baishou_memory_enabled";

fn select_policy(
    saved: Option<&str>,
    global: Option<&str>,
    recall: Option<&str>,
    write: Option<&str>,
) -> u8 {
    match saved.or(global) {
        Some("1") => ALL,
        Some(_) => 0,
        None if recall.is_none() && write.is_none() => ALL,
        None => {
            (if recall == Some("1") { RECALL } else { 0 })
                | (if write == Some("1") { WRITE } else { 0 })
        }
    }
}

pub(crate) fn policy(saved: Option<&str>) -> u8 {
    select_policy(
        saved,
        std::env::var("HINO_BAISHOU_MEMORY").ok().as_deref(),
        std::env::var("HINO_BAISHOU_RECALL").ok().as_deref(),
        std::env::var("HINO_BAISHOU_WRITE").ok().as_deref(),
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemorySettings {
    enabled: bool,
    recall: bool,
    write: bool,
    status: &'static str,
    error: Option<HostError>,
}

async fn settings(app: &AppState, host: &ManagedHost) -> MemorySettings {
    let flags = app.baishou_flags();
    let (status, error) = if flags == 0 {
        ("disabled", None)
    } else {
        match host {
            Ok(host) => host.health().await,
            Err(error) => ("unavailable", Some(error.clone())),
        }
    };
    MemorySettings {
        enabled: flags != 0,
        recall: flags & RECALL != 0,
        write: flags & WRITE != 0,
        status,
        error,
    }
}

#[tauri::command]
pub(crate) async fn baishou_memory_status(
    app: State<'_, AppState>,
    host: State<'_, ManagedHost>,
) -> Result<MemorySettings, String> {
    Ok(settings(&app, &host).await)
}

#[tauri::command]
pub(crate) async fn set_baishou_memory_enabled(
    app: State<'_, AppState>,
    host: State<'_, ManagedHost>,
    enabled: bool,
) -> Result<MemorySettings, String> {
    let _admin = app.baishou_admin.lock().await;
    app.with_db(|db| db.set_setting(KEY, if enabled { "1" } else { "0" }))?;
    app.set_baishou_flags(if enabled { ALL } else { 0 });
    if let Ok(host) = host.inner() {
        if enabled {
            if host.status().await.is_ok() {
                app.schedule_baishou_replay();
            }
        } else if let Err(error) = host.pause().await {
            eprintln!("BaiShou pause: {}", error.code);
        }
    }
    Ok(settings(&app, &host).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_default_and_persisted_disable_override_environment() {
        assert_eq!(select_policy(None, None, None, None), ALL);
        assert_eq!(select_policy(None, Some("1"), None, None), ALL);
        assert_eq!(select_policy(Some("0"), Some("1"), Some("1"), Some("1")), 0);
        assert_eq!(select_policy(Some("1"), Some("0"), None, None), ALL);
        assert_eq!(select_policy(None, None, Some("1"), None), RECALL);
    }
}
