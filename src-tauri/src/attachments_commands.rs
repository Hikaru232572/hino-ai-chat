use crate::{attachments::StagedAttachment, chat::AppState, models::Attachment};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub(crate) async fn choose_attachment_files(app: AppHandle) -> Result<Vec<String>, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().add_filter(
        "聊天附件",
        &[
            "png", "jpg", "jpeg", "webp", "wav", "mp3", "mp4", "pdf", "md", "markdown", "txt", "csv", "docx", "xlsx",
        ],
    );
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_files(move |files| {
        let _ = send.send(files);
    });
    let files = receive.await.map_err(|_| "文件选择窗口已关闭。")?;
    files
        .unwrap_or_default()
        .into_iter()
        .map(|file| {
            file.into_path()
                .map(|path| path.to_string_lossy().into_owned())
                .map_err(|_| "请选择本地文件。".into())
        })
        .collect()
}

#[derive(Serialize)]
pub(crate) struct AttachmentImportResult {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    attachment: Option<Attachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[tauri::command]
pub(crate) async fn import_attachment_paths(
    app: AppHandle,
    bot_id: String,
    draft_id: String,
    paths: Vec<String>,
) -> Result<Vec<AttachmentImportResult>, String> {
    if paths.len() > crate::attachments::MAX_ATTACHMENTS {
        return Err("一次最多可导入 12 个附件。".into());
    }
    let root = app
        .state::<AppState>()
        .with_db(|db| db.attachment_storage())?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        paths
            .into_iter()
            .map(|path| {
                let result =
                    StagedAttachment::from_path(&root, Path::new(&path)).and_then(|staged| {
                        state.with_db(|db| db.publish_attachment(&bot_id, &draft_id, staged))
                    });
                match result {
                    Ok(attachment) => AttachmentImportResult {
                        path,
                        attachment: Some(attachment),
                        error: None,
                    },
                    Err(error) => AttachmentImportResult {
                        path,
                        attachment: None,
                        error: Some(error),
                    },
                }
            })
            .collect()
    })
    .await
    .map_err(|_| "附件导入失败，请重试。".into())
}

#[tauri::command]
pub(crate) async fn import_attachment_bytes(
    app: AppHandle,
    bot_id: String,
    draft_id: String,
    name: String,
    bytes: Vec<u8>,
) -> Result<Attachment, String> {
    let root = app
        .state::<AppState>()
        .with_db(|db| db.attachment_storage())?;
    tauri::async_runtime::spawn_blocking(move || {
        let staged = StagedAttachment::from_bytes(&root, &name, &bytes)?;
        app.state::<AppState>()
            .with_db(|db| db.publish_attachment(&bot_id, &draft_id, staged))
    })
    .await
    .map_err(|_| "剪贴板附件导入失败，请重试。".to_string())?
}

#[tauri::command]
pub(crate) fn reconcile_attachment_drafts(
    state: State<'_, AppState>,
    kept: Vec<String>,
) -> Result<(), String> {
    state.with_db(|db| db.reconcile_attachment_drafts(&kept))
}

#[tauri::command]
pub(crate) fn discard_attachment(
    state: State<'_, AppState>,
    bot_id: String,
    draft_id: String,
    attachment_id: String,
) -> Result<(), String> {
    state.with_db(|db| db.discard_draft_attachment(&bot_id, &draft_id, &attachment_id))
}

#[tauri::command]
pub(crate) async fn preview_attachment(
    state: State<'_, AppState>,
    bot_id: String,
    conversation_id: Option<String>,
    draft_id: Option<String>,
    attachment_id: String,
    page: Option<u32>,
    sheet: Option<String>,
) -> Result<serde_json::Value, String> {
    let (attachment, path) = state.with_db(|db| {
        db.attachment_for_preview(
            &bot_id,
            conversation_id.as_deref(),
            draft_id.as_deref(),
            &attachment_id,
        )
    })?;
    crate::attachment_readers::preview(&path, &attachment.media_type, page, sheet.as_deref()).await
}

#[tauri::command]
pub(crate) fn open_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    bot_id: String,
    conversation_id: Option<String>,
    draft_id: Option<String>,
    attachment_id: String,
) -> Result<(), String> {
    state.with_db(|db| {
        let (_, path) = db.attachment_for_preview(
            &bot_id,
            conversation_id.as_deref(),
            draft_id.as_deref(),
            &attachment_id,
        )?;
        app.opener()
            .open_path(path.to_string_lossy().into_owned(), None::<&str>)
            .map_err(|_| "无法打开附件。请检查是否安装了支持此格式的查看器。".into())
    })
}
