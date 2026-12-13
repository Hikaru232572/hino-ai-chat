use super::{
    policy::validate_navigation_url, BrowserInputEvent, BrowserViewState, NavAction, TabAction,
};
use crate::chat::AppState;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};
use tauri_plugin_dialog::DialogExt;

pub(crate) fn attach_events(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let database = state.db.clone();
    state.browser.set_publisher(Arc::new(move |download| {
        let db = database
            .lock()
            .map_err(|_| "Browser artifact database is unavailable.")?;
        super::publish_download(db.as_ref().map_err(Clone::clone)?, download)
    }))?;
    let mut views = state.browser.subscribe();
    let mut frames = state.browser.subscribe_frames();
    let mut artifacts = state.browser.artifacts.subscribe();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let target = EventTarget::webview_window("main");
        loop {
            let result = tokio::select! {
                result = views.changed() => {
                    if result.is_err() { break; }
                    let data = views.borrow_and_update().clone();
                    app.emit_to(target.clone(), "browser:state", data)
                }
                result = frames.changed() => {
                    if result.is_err() { break; }
                    let data = frames.borrow_and_update().clone();
                    app.emit_to(target.clone(), "browser:frame", data)
                }
                result = artifacts.recv() => match result {
                    Ok(artifact) => app.emit_to(target.clone(), "browser:artifact", artifact),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Err(error) => {
                        eprintln!("Browser artifact notifications: {error}");
                        continue;
                    }
                },
            };
            if let Err(error) = result {
                eprintln!("Browser view notification: {error}");
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn get_browser_state(state: State<'_, AppState>) -> Result<BrowserViewState, String> {
    Ok(state.browser.view())
}

#[tauri::command]
pub async fn start_browser(
    state: State<'_, AppState>,
    url: Option<String>,
) -> Result<BrowserViewState, String> {
    if let Some(url) = &url {
        validate_navigation_url(url)?;
    }
    let path = state.with_db(|db| db.setting("browser_executable_path"))?;
    state.browser.ensure_started(path.as_deref()).await?;
    match url {
        Some(url) => state.browser.user_navigate(&url).await,
        None => Ok(state.browser.view()),
    }
}

#[tauri::command]
pub async fn stop_browser(state: State<'_, AppState>) -> Result<BrowserViewState, String> {
    state.browser.stop().await?;
    Ok(state.browser.view())
}

#[tauri::command]
pub async fn set_browser_takeover(
    state: State<'_, AppState>,
    active: bool,
) -> Result<BrowserViewState, String> {
    state.browser.set_takeover(active).await
}

#[tauri::command]
pub async fn browser_user_navigate(
    state: State<'_, AppState>,
    url: String,
) -> Result<BrowserViewState, String> {
    state.browser.user_navigate(&url).await
}

#[tauri::command]
pub async fn browser_user_nav_action(
    state: State<'_, AppState>,
    action: NavAction,
) -> Result<BrowserViewState, String> {
    state.browser.user_nav_action(action).await
}

#[tauri::command]
pub async fn browser_user_tab_action(
    state: State<'_, AppState>,
    action: TabAction,
    tab_id: Option<String>,
    url: Option<String>,
) -> Result<BrowserViewState, String> {
    state
        .browser
        .user_tab_action(action, tab_id.as_deref(), url.as_deref())
        .await
}

#[tauri::command]
pub async fn browser_user_input(
    state: State<'_, AppState>,
    event: BrowserInputEvent,
) -> Result<(), String> {
    state.browser.user_input(event).await
}

#[tauri::command]
pub async fn browser_user_choose_file(
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<BrowserViewState, String> {
    let ticket = state.browser.file_picker_ticket().await?;
    let dialog = app.dialog().file();
    let dialog = match app.get_webview_window("main") {
        Some(window) => dialog.set_parent(&window),
        None => dialog,
    };
    let (reply, selected) = tokio::sync::oneshot::channel();
    dialog.pick_file(move |path| {
        if reply.send(path).is_err() {
            eprintln!("Browser file selection was abandoned.");
        }
    });
    match selected
        .await
        .map_err(|_| "Browser file picker closed before returning.")?
    {
        Some(path) => {
            let path = path
                .into_path()
                .map_err(|_| "The selected file is not a local path.")?;
            state.browser.choose_file(ticket, &path).await
        }
        None => Ok(state.browser.view()),
    }
}
