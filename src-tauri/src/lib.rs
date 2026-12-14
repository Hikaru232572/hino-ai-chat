pub mod api;
pub mod artifacts;
pub mod workspace_undo;
mod agent_egress;
mod openai_bridge;
mod attachment_agent;
mod attachments;
mod attachments_commands;
mod attachment_readers;
pub mod agent_models;
pub mod baishou_host;
pub mod browser;
pub mod chat;
pub mod magpie_state;
pub mod magpie;
pub mod claude;
pub mod claude_sdk;
pub mod sdk_updater;
pub mod app_updater;
mod claude_files;
mod claude_import;
pub mod memory_mcp;
pub mod mcp_registry;
pub mod skills_manager;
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
pub mod hino_core;
pub mod side_chat;
pub mod automations;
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
            let chat_state = chat::AppState::new(database).with_browser_root(default.clone());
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
            chat_state.delegation_owner.set(hino_core::delegation::Owner::Desktop(app.handle().clone()))
                .map_err(|_| std::io::Error::other("派单运行器已配置。"))?;
            app.manage(chat_state);
            browser::commands::attach_events(app.handle().clone()).map_err(std::io::Error::other)?;
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<chat::AppState>();
                    if let Err(error) = state.recover_media_jobs() {
                        eprintln!("媒体任务恢复失败：{error}");
                        return;
                    }
                    if let Err(error) = state.run_media_jobs(&state.media_shutdown).await {
                        eprintln!("媒体任务轮询停止：{error}");
                    }
                });
            }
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
            automations::start(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<chat::AppState>();
                state.codex.stopped.cancel();
                if let Err(error) = state.automations.stop() {
                    eprintln!("Automation shutdown: {error}");
                }
                match state.side_chats.lock() {
                    Ok(runs) => runs.values().for_each(tokio_util::sync::CancellationToken::cancel),
                    Err(error) => eprintln!("Side Chat shutdown: {error}"),
                }
                api.prevent_close();
                state.cancel_all();
                let w = window.clone();
                tauri::async_runtime::spawn(async move {
                    let state = w.state::<chat::AppState>();
                    if let Err(error) = state.browser.shutdown().await {
                        eprintln!("Browser shutdown: {error}");
                    }
                    loop {
                        if !state.has_active_runs() && state.automations.is_idle()
                            && state.codex.active.lock().map(|a| a.is_none()).unwrap_or(false)
                        {
                            if let Err(error) = w.destroy() {
                                eprintln!("Window teardown: {error}");
                            }
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            baishou_host::commands::baishou_status,
            baishou_host::commands::clear_stale_lock_and_restart,
            baishou_host::commands::memory_store,
            baishou_host::commands::memory_list,
            baishou_host::commands::memory_search,
            baishou_host::commands::memory_delete,
            baishou_host::settings::baishou_memory_status,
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
            browser::commands::get_browser_state,
            browser::commands::start_browser,
            browser::commands::stop_browser,
            browser::commands::set_browser_takeover,
            browser::commands::browser_user_navigate,
            browser::commands::browser_user_nav_action,
            browser::commands::browser_user_tab_action,
            browser::commands::browser_user_input,
            browser::commands::browser_user_choose_file,
            commands::bootstrap,
            commands::budget_defaults,
            commands::save_budget_defaults,
            commands::refresh_model_metadata,
            commands::get_model_capabilities,
            commands::get_magpie_model_capabilities,
            commands::list_conversations,
            commands::read_messages,
            commands::new_conversation,
            commands::set_conversation_agent_model,
            commands::delete_conversation,
            commands::get_agent_workspace,
            commands::choose_workspace_directory,
            commands::list_mcp_servers,
            commands::save_mcp_server,
            commands::test_mcp_server,
            commands::delete_mcp_server,
            commands::set_mcp_tool_policy,
            commands::list_skills,
            commands::preview_skill_source,
            commands::read_installed_skill,
            commands::install_skill,
            commands::set_skill_enabled,
            commands::delete_skill,
            commands::choose_skill_directory,
            commands::set_agent_workspace,
            commands::set_bot_workspace,
            commands::add_project_folder,
            commands::remove_project_folder,
            commands::get_conversation_usage,
            commands::save_provider,
            commands::delete_provider,
            commands::get_hino_core_model,
            commands::set_hino_core_model,
            commands::list_delegated_tasks,
            commands::list_memory_candidates,
            commands::approve_memory_candidate,
            commands::dismiss_memory_candidate,
            commands::list_agent_models,
            commands::save_agent_model,
            commands::delete_agent_model,
            commands::activate_agent_model,
            commands::get_magpie_status,
            commands::refresh_magpie,
            commands::scan_local_magpie,
            commands::save_magpie_gateway,
            commands::select_magpie_model,
            commands::test_magpie_model,
            commands::test_agent_model,
            commands::verify_agent_model_matrix,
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
            commands::chat_model_profile,
            commands::save_chat_model_profile,
            commands::media_route_options,
            commands::plan_media_operation,
            commands::submit_media_operation,
            commands::stop_media_operation,
            commands::list_media_jobs,
            commands::open_media_output,
            artifacts::list_artifacts,
            artifacts::list_agent_runs,
            artifacts::read_artifact_preview,
            artifacts::read_media_output_preview,
            artifacts::open_artifact,
            artifacts::reveal_artifact_in_folder,
            artifacts::list_workspace_files,
            automations::list_automations,
            automations::save_automation,
            automations::toggle_automation,
            automations::delete_automation,
            automations::run_automation_now,
            automations::list_automation_runs,
            side_chat::side_chat_ask,
            side_chat::stop_side_chat,
            commands::list_workspace_undo_records,
            commands::revert_workspace_run,
            commands::read_workspace_undo_diff,
            commands::revert_workspace_file,
            artifacts::read_workspace_file_preview,
            artifacts::open_workspace_file,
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
            memory::history_commands::search_history,
            memory::history_commands::history_index_status,
            memory::history_commands::index_history_step,
            memory::history_commands::history_neighbors,
            memory::history_commands::history_source,
            memory::history_commands::memory_remote_authorization,
            memory::history_commands::set_memory_chat_authorization,
            commands::get_sdk_update_status,
            commands::check_sdk_update,
            commands::install_sdk_update,
            commands::rollback_sdk_to_bundled,
            commands::get_app_update_config,
            commands::save_app_update_config,
            commands::check_app_update,
            commands::download_and_install_app_update,
            commands::open_external_url,
        ])
        .build(context)
        .expect("hino AI Chat could not start");
    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            app_handle.state::<chat::AppState>().media_shutdown.cancel();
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
