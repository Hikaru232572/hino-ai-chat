use super::{BaiShouHost, HostError, Status};
use crate::chat::AppState;
use serde_json::Value;
use std::sync::Arc;
use tauri::State;

pub(crate) type ManagedHost = Result<Arc<BaiShouHost>, HostError>;

fn check_enabled(app: &AppState) -> Result<(), HostError> {
    if app.baishou_flags() == 0 {
        Err(HostError::new("MEMORY_DISABLED", "BaiShou 记忆未启用。"))
    } else {
        Ok(())
    }
}

fn check_bot(app: &AppState, bot_id: &str) -> Result<(), HostError> {
    let db = app
        .db
        .lock()
        .map_err(|_| HostError::new("BOT_LOOKUP_FAILED", "本地数据库状态不可用。"))?;
    db.as_ref()
        .map_err(|message| HostError::new("BOT_LOOKUP_FAILED", message))?
        .bot(bot_id)
        .map_err(|message| HostError::new("BOT_LOOKUP_FAILED", message))
        .and_then(|bot| {
            if bot.memory_mode == "baishou" {
                Ok(())
            } else {
                Err(HostError::new("MEMORY_DISABLED", "此 Bot 的专属长期记忆未开启。"))
            }
        })
}

async fn eligible_bot<'a>(
    host: &'a ManagedHost,
    app: &AppState,
    bot_id: &str,
) -> Result<(&'a BaiShouHost, tokio::sync::OwnedMutexGuard<()>), HostError> {
    check_enabled(app)?;
    check_bot(app, bot_id)?;
    let host = host.as_ref().map_err(Clone::clone)?;
    let permit = host.lock_bot(bot_id).await;
    check_bot(app, bot_id)?;
    Ok((host, permit))
}

#[tauri::command]
pub(crate) async fn baishou_status(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
) -> Result<Status, HostError> {
    let _admin = app.baishou_admin.lock().await;
    check_enabled(&app)?;
    let status = host
        .inner()
        .as_ref()
        .map_err(Clone::clone)?
        .status()
        .await?;
    app.schedule_baishou_replay();
    Ok(status)
}

#[tauri::command]
pub(crate) async fn clear_stale_lock_and_restart(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
    confirmed_exclusive: bool,
) -> Result<Status, HostError> {
    let _admin = app.baishou_admin.lock().await;
    check_enabled(&app)?;
    let status = host
        .inner()
        .as_ref()
        .map_err(Clone::clone)?
        .clear_stale_lock_and_restart(confirmed_exclusive)
        .await?;
    app.schedule_baishou_replay();
    Ok(status)
}

#[tauri::command]
pub(crate) async fn memory_store(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
    bot_id: String,
    content: String,
    tags: Option<Vec<String>>,
) -> Result<Value, HostError> {
    let _admin = app.baishou_admin.lock().await;
    let (host, _permit) = eligible_bot(host.inner(), &app, &bot_id).await?;
    if tags.as_ref().is_some_and(|tags| {
        tags.iter()
            .any(|tag| tag == "auto" || tag.starts_with("src:"))
    }) {
        return Err(HostError::new(
            "RESERVED_TAG",
            "auto 和 src: 标签保留给自动记忆。",
        ));
    }
    host.store(&bot_id, &content, tags).await
}

#[tauri::command]
pub(crate) async fn memory_list(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
    bot_id: String,
) -> Result<Value, HostError> {
    let _admin = app.baishou_admin.lock().await;
    let (host, _permit) = eligible_bot(host.inner(), &app, &bot_id).await?;
    host.list(&bot_id).await
}

#[tauri::command]
pub(crate) async fn memory_search(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
    bot_id: String,
    query: String,
    top_k: Option<u32>,
) -> Result<Value, HostError> {
    let _admin = app.baishou_admin.lock().await;
    let (host, _permit) = eligible_bot(host.inner(), &app, &bot_id).await?;
    host.search(&bot_id, &query, top_k).await
}

#[tauri::command]
pub(crate) async fn memory_delete(
    host: State<'_, ManagedHost>,
    app: State<'_, AppState>,
    bot_id: String,
    memory_id: String,
) -> Result<Value, HostError> {
    let _admin = app.baishou_admin.lock().await;
    let (host, _permit) = eligible_bot(host.inner(), &app, &bot_id).await?;
    host.discard_pending_record(&bot_id, &memory_id).await?;
    host.delete(&bot_id, &memory_id).await
}
