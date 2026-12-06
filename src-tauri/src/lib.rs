pub mod api;
mod agent_egress;
mod attachment_agent;
mod attachments;
mod attachments_commands;
mod attachment_readers;
pub mod agent_models;
#[cfg(not(feature = "legacy-memory"))]
pub mod baishou_host;
pub mod chat;
pub mod magpie_state;
pub mod magpie;
pub mod claude;
pub mod claude_sdk;
mod claude_files;
mod claude_import;
pub mod memory_mcp;
pub mod native;
mod tool_permission;
mod weather;
mod interactive_operations;
mod realtime_operations;
mod codex_store;
mod codex_jobs;
pub mod reminders;
mod chat_store;
mod commands;
pub mod context;
pub mod db;
pub mod dispatch;
pub mod external_mcp;
pub mod memory;
mod migrations;
pub mod models;
pub mod model_capabilities;
pub mod model_operations;
mod model_specs;
pub mod media_jobs;
pub(crate) mod media_gateway;
pub mod speech;
pub mod stream_progress;
pub mod plugins;
pub mod proxy;
pub mod secrets;

pub fn run() {
    use tauri::Manager;
    let mut context = tauri::generate_context!();
    if cfg!(debug_assertions) && context.config().identifier == "chat.hino.desktop" {
        context.config_mut().identifier.push_str(".debug");
    }
    let app = tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol(plugins::resources::PACKAGE_SCHEME, |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(plugins::resources::handle_package_request(&app, request));
            });
        })
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let resource_dir = app.path().resource_dir()?;
            crate::claude_sdk::set_resource_dir(resource_dir.clone());
            crate::attachment_readers::set_resource_dir(resource_dir.clone());
            #[cfg(not(debug_assertions))]
            let default = std::env::var_os("LOCALAPPDATA")
                .map(std::path::PathBuf::from)
                .unwrap_or(app.path().app_local_data_dir()?)
                .join("hino-ai-chat");
            #[cfg(debug_assertions)]
            let default = match std::env::var_os("HINO_DATA_DIR") {
                Some(path) if !path.is_empty() => std::path::PathBuf::from(path),
                _ => app.path().app_local_data_dir()?.join("debug-data"),
            };
            let database = std::fs::create_dir_all(&default)
                .map_err(|_| "无法创建本地数据目录。".to_string())
                .and_then(|_| db::Db::open(&default.join("chat.sqlite")))
                .map(|db| {
                    // The single-instance startup owns this desktop profile;
                    // leases left by an interrupted turn cannot be reused.
                    db.recover_attachment_leases(std::time::Duration::ZERO);
                    db
                });
            app.manage(plugins::PluginHost::new(default.clone()));
            let chat_state = chat::AppState::new(database);
            #[cfg(not(feature = "legacy-memory"))]
            let chat_state = {
                #[cfg(debug_assertions)]
                let config = baishou_host::Config::development(&default);
                #[cfg(not(debug_assertions))]
                let config = baishou_host::Config::release(&resource_dir, &default);
                let host = config
                    .and_then(baishou_host::BaiShouHost::new)
                    .map(std::sync::Arc::new);
                let flags = match chat_state.with_db(|db| db.setting(baishou_host::settings::KEY)) {
                    Ok(saved) => baishou_host::settings::policy(saved.as_deref()),
                    Err(_) => 0,
                };
                let chat_state = match &host {
                    Ok(host) => chat_state.with_baishou_recall(host.clone()).with_baishou_write(host.clone()),
                    Err(_) => chat_state,
                };
                chat_state.set_baishou_flags(flags);
                let chat_state = chat_state.with_baishou_lifecycle(host.clone());
                app.manage(host);
                chat_state
            };
            app.manage(chat_state);
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<chat::AppState>();
                    if let Err(error) = state.recover_media_jobs() {
                        eprintln!("媒体任务恢复失败：{error}");
                        return;
                    }
                    if state.media_operations_enabled() {
                        if let Err(error) = state.run_media_jobs(&state.media_shutdown).await {
                            eprintln!("媒体任务轮询停止：{error}");
                        }
                    }
                });
            }
            #[cfg(not(feature = "legacy-memory"))]
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<baishou_host::commands::ManagedHost>();
                    let app = handle.state::<chat::AppState>();
                    if let Ok(host) = state.inner() {
                        if let Err(error) = host.scrub_pending_text() {
                            eprintln!("BaiShou queue migration: {}", error.code);
                        }
                    }
                    let _admin = app.baishou_admin.lock().await;
                    if app.baishou_flags() == 0 {
                        return;
                    }
                    let result = match state.inner() {
                        Ok(host) => host.status().await.map(|_| ()),
                        Err(error) => Err(error.clone()),
                    };
                    match result {
                        Ok(()) => app.schedule_baishou_replay(),
                        Err(error) => eprintln!("BaiShou {}: {}", error.code, error.message),
                    }
                });
            }
            {
                let host = app.state::<plugins::PluginHost>();
                host.runtime().attach_app(app.handle().clone());
            }
            let plugin_app = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || plugins::start_enabled_plugins(&plugin_app));
            {
                let state = app.state::<chat::AppState>();
                state.with_db(|db| db.recover_codex_tasks()).map_err(std::io::Error::other)?;
                state.with_db(|db| db.recover_reminders()).map_err(std::io::Error::other)?;
            }
            codex_jobs::start(app.handle().clone());
            #[cfg(feature = "legacy-memory")]
            {
                let state = app.state::<chat::AppState>();
                let _ = state.with_db(|db| db.recover_memory_jobs(&state.background.session));
                let memory_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        let state = memory_handle.state::<chat::AppState>();
                        if state.background.stopped.is_cancelled() {
                            break;
                        }
                        if let Ok(Some((input, cancel))) = state.begin_memory_work() {
                            state.run_memory_work(input, cancel).await;
                        }
                    }
                });
                // Local lexical indexing only. Durable DB work resumes on next launch.
                // Foreground generation has priority; this index loop never calls APIs.
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        let state = handle.state::<chat::AppState>();
                        if state.index_cancel.is_cancelled() {
                            break;
                        }
                        if state.active.lock().map(|a| a.is_some()).unwrap_or(true) {
                            continue;
                        }
                        let bots = state.with_db(|db| db.bots()).unwrap_or_default();
                        for bot in bots {
                            if state.index_cancel.is_cancelled() {
                                break;
                            }
                            let pending = state
                                .with_db(|db| {
                                    let s = db.memory_store();
                                    let scope = s.scope(&bot.id).map_err(|e| e.to_string())?;
                                    s.history_index_status(&scope)
                                        .map(|s| !s.complete)
                                        .map_err(|e| e.to_string())
                                })
                                .unwrap_or(false);
                            if pending {
                                let _ = state.index_history_step(&bot.id);
                            }
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<chat::AppState>();
                state.codex.stopped.cancel();
                if memory::LEGACY_MEMORY_ENABLED {
                    state.index_cancel.cancel();
                    let _ = state.shutdown_memory_work();
                }
                let cancel = state
                    .active
                    .lock()
                    .ok()
                    .and_then(|a| a.as_ref().map(|a| a.cancel.clone()));
                if cancel.is_some() || state.codex.active.lock().map(|a| a.is_some()).unwrap_or(true) {
                    api.prevent_close();
                    if let Some(cancel) = cancel { cancel.cancel(); }
                    let w = window.clone();
                    tauri::async_runtime::spawn(async move {
                        loop {
                            let state = w.state::<chat::AppState>();
                            if state
                                .active
                                .lock()
                                .map(|a| a.is_none())
                                .unwrap_or(true) && state.codex.active.lock().map(|a| a.is_none()).unwrap_or(false)
                            {
                                let _ = w.destroy();
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::baishou_status,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::clear_stale_lock_and_restart,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::memory_store,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::memory_list,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::memory_search,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::commands::memory_delete,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::settings::baishou_memory_status,
            #[cfg(not(feature = "legacy-memory"))]
            baishou_host::settings::set_baishou_memory_enabled,
            plugins::list_plugins,
            plugins::install_plugin,
            plugins::set_plugin_enabled,
            plugins::delete_plugin,
            plugins::rollback_plugin,
            plugins::plugin_config,
            plugins::save_plugin_config,
            plugins::plugin_appearance,
            plugins::plugin_media_url,
            plugins::plugin_server_call,
            plugins::plugins_startup_skipped,
            codex_jobs::list_codex_tasks,
            reminders::list_reminders,
            reminders::cancel_reminder,
            tool_permission::resolve_tool_permission,
            commands::bootstrap,
            commands::budget_defaults,
            commands::save_budget_defaults,
            commands::refresh_model_metadata,
            commands::get_model_capabilities,
            commands::get_magpie_model_capabilities,
            #[cfg(feature = "legacy-memory")]
            memory::control_commands::interpret_memory_control,
            #[cfg(feature = "legacy-memory")]
            memory::control_commands::list_memory_controls,
            #[cfg(feature = "legacy-memory")]
            memory::control_commands::resolve_memory_control,
            commands::list_conversations,
            commands::read_messages,
            commands::new_conversation,
            commands::delete_conversation,
            commands::get_agent_workspace,
            commands::set_agent_workspace,
            commands::save_provider,
            commands::delete_provider,
            commands::list_agent_models,
            commands::save_agent_model,
            commands::delete_agent_model,
            commands::activate_agent_model,
            commands::get_magpie_status,
            commands::refresh_magpie,
            commands::save_magpie_gateway,
            commands::select_magpie_model,
            commands::test_magpie_model,
            commands::test_agent_model,
            commands::preview_claude_import,
            commands::import_claude_extensions,
            commands::select_model,
            commands::remember_conversation,
            commands::set_theme,
            commands::set_agent_permission_mode,
            attachments_commands::choose_attachment_files,
            attachments_commands::import_attachment_paths,
            attachments_commands::import_attachment_bytes,
            attachments_commands::discard_attachment,
            attachments_commands::reconcile_attachment_drafts,
            attachments_commands::preview_attachment,
            attachments_commands::open_attachment,
            commands::send_message,
            commands::stop_generation,
            #[cfg(feature = "legacy-memory")]
            commands::chat_privacy_status,
            #[cfg(feature = "legacy-memory")]
            commands::cancel_chat_privacy,
            commands::chat_model_profile,
            commands::save_chat_model_profile,
            commands::media_route_options,
            commands::plan_media_operation,
            commands::submit_media_operation,
            commands::stop_media_operation,
            commands::list_media_jobs,
            commands::open_media_output,
            interactive_operations::interactive_model_routes,
            interactive_operations::run_interactive_model_operation,
            interactive_operations::get_native_output,
            realtime_operations::realtime_model_routes,
            realtime_operations::start_realtime,
            realtime_operations::send_realtime,
            realtime_operations::stop_realtime,
            commands::save_bot,
            commands::read_bot_avatar,
            commands::bot_conversation_count,
            commands::delete_bot,
            #[cfg(feature = "legacy-memory")]
            memory::commands::list_memories,
            #[cfg(feature = "legacy-memory")]
            memory::commands::mutate_memory,
            #[cfg(feature = "legacy-memory")]
            memory::commands::memory_sources,
            memory::history_commands::search_history,
            memory::history_commands::history_index_status,
            memory::history_commands::index_history_step,
            memory::history_commands::history_neighbors,
            memory::history_commands::history_source,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::memory_settings,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::memory_history_ranges,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::configure_memory,
            memory::job_commands::memory_remote_authorization,
            memory::job_commands::set_memory_chat_authorization,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::revoke_memory_organizer_authorization,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::authorize_memory_backfill,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::retry_memory_job,
            #[cfg(feature = "legacy-memory")]
            memory::job_commands::memory_input_activity
        ])
        .build(context)
        .expect("hino AI Chat could not start");
    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            app_handle.state::<chat::AppState>().media_shutdown.cancel();
            #[cfg(not(feature = "legacy-memory"))]
            if let Ok(host) = app_handle.state::<baishou_host::commands::ManagedHost>().inner() {
                let result = tauri::async_runtime::block_on(async {
                    app_handle.state::<chat::AppState>().drain_baishou_writes().await;
                    host.shutdown().await
                });
                if let Err(error) = result {
                    eprintln!("BaiShou {}: {}", error.code, error.message);
                }
            }
            let host = app_handle.state::<plugins::PluginHost>();
            host.runtime().stop_all();
        }
    });
}
