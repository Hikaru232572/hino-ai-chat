//! User-initiated native and speech operations. The desktop dialog approves
//! one frozen payload. Dispatch and publication revalidate the same binding.
use crate::{
    attachments::ScopedAttachment,
    chat::AppState,
    commands::confirm_operation,
    db::Db,
    memory::ExpectedVersions,
    model_capabilities::{
        self, CHAT_STRUCTURED, EXTERNAL_MCP, NATIVE_GENERATE, NATIVE_IMAGE_OUTPUT,
        NATIVE_REASONING, REALTIME_SESSION, SEARCH_NATIVE, SPEECH_SYNTHESIZE, SPEECH_TRANSCRIBE,
    },
    models::{self, Endpoint},
    native::{self, NativeInput, NativePart, NativeRequestConfig},
    speech::{self, SpeechAudio, SpeechRoute},
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, State};
use tokio::io::AsyncReadExt;

const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROMPT: usize = 8000;
const CONTINUATION: &str = "native.continuation";
const CONTINUATION_TTL: Duration = Duration::from_secs(1800);
const MAX_CACHED_CONVERSATIONS: usize = 4;

#[derive(Default)]
pub(crate) struct NativeContinuations(Mutex<HashMap<String, Arc<NativeChain>>>);

struct NativeChain {
    wire: native::NativeContinuation,
    bot: String,
    versions: ExpectedVersions,
    revision: i64,
    last_reply: String,
    saved: Instant,
}

impl NativeChain {
    fn check(
        &self,
        db: &Db,
        operation: &InteractiveOperation,
        frozen: &Frozen,
    ) -> Result<(), String> {
        let current = db
            .conn
            .query_row(
                "SELECT id FROM messages WHERE conversation_id=? ORDER BY seq DESC LIMIT 1",
                [&operation.conversation_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| "无法核对原生续接历史。")?;
        if self.saved.elapsed() >= CONTINUATION_TTL
            || self.bot != frozen.bot
            || self.versions != frozen.versions
            || self.revision != frozen.history_revision
            || current.as_deref() != Some(&self.last_reply)
            || !db.native_output_available(&operation.conversation_id, &self.last_reply)?
        {
            return Err("原生续接已失效，请取消续接后开启新原生回合。".into());
        }
        Ok(())
    }
}

impl NativeContinuations {
    fn get(&self, conversation: &str) -> Option<Arc<NativeChain>> {
        let mut items = self.0.lock().ok()?;
        items.retain(|_, chain| chain.saved.elapsed() < CONTINUATION_TTL);
        items.get(conversation).cloned()
    }

    fn replace(&self, conversation: &str, chain: Option<NativeChain>) {
        let Ok(mut items) = self.0.lock() else { return };
        items.retain(|_, chain| chain.saved.elapsed() < CONTINUATION_TTL);
        items.remove(conversation);
        if let Some(chain) = chain {
            if items.len() >= MAX_CACHED_CONVERSATIONS {
                if let Some(oldest) = items
                    .iter()
                    .min_by_key(|(_, chain)| chain.saved)
                    .map(|(key, _)| key.clone())
                {
                    items.remove(&oldest);
                }
            }
            items.insert(conversation.to_owned(), Arc::new(chain));
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractiveRoute {
    model_ref: String,
    model_name: String,
    operation_id: &'static str,
    search: bool,
    structured: bool,
    image_output: bool,
    reasoning: bool,
    continuation: bool,
    inline_mimes: Vec<String>,
}

fn native_inline_mimes(state: &AppState) -> Vec<String> {
    [
        (
            "image.understand",
            &["image/png", "image/jpeg", "image/webp"][..],
        ),
        ("audio.understand", &["audio/wav", "audio/mpeg"]),
        ("video.understand", &["video/mp4"]),
        (
            "file.understand",
            &["application/pdf", "text/plain", "text/markdown", "text/csv"],
        ),
    ]
    .into_iter()
    .filter(|(use_id, _)| state.operation_enabled(use_id))
    .flat_map(|(_, types)| types.iter().map(|mime| (*mime).into()))
    .collect()
}

#[tauri::command]
pub fn interactive_model_routes(
    state: State<'_, AppState>,
) -> Result<Vec<InteractiveRoute>, String> {
    let mut routes = Vec::new();
    if state.operation_enabled(EXTERNAL_MCP) && configured_mcp().is_ok() {
        routes.push(InteractiveRoute {
            model_ref: EXTERNAL_MCP.into(),
            model_name: "已配置工具".into(),
            operation_id: EXTERNAL_MCP,
            search: false,
            structured: false,
            image_output: false,
            reasoning: false,
            continuation: false,
            inline_mimes: Vec::new(),
        });
    }
    if state.operation_enabled(NATIVE_GENERATE) {
        for entry in state.with_db(Db::agent_models)? {
            if entry.provider == "custom" && native::is_native_url(&entry.base_url) {
                routes.push(InteractiveRoute {
                    model_ref: entry.id,
                    model_name: entry.name,
                    operation_id: NATIVE_GENERATE,
                    search: state.operation_enabled(SEARCH_NATIVE),
                    structured: state.operation_enabled(CHAT_STRUCTURED),
                    image_output: state.operation_enabled(NATIVE_IMAGE_OUTPUT),
                    reasoning: state.operation_enabled(NATIVE_REASONING),
                    continuation: state.operation_enabled(CONTINUATION),
                    inline_mimes: native_inline_mimes(&state),
                });
            }
        }
    }
    if state.operation_enabled(SPEECH_TRANSCRIBE)
        || state.operation_enabled(SPEECH_SYNTHESIZE)
        || crate::realtime_operations::enabled(&state)
    {
        let status = state.magpie_status()?;
        for model in status
            .models
            .iter()
            .filter(|model| model.kind.as_deref() == Some("audio"))
        {
            let snapshot =
                model_capabilities::resolve_magpie(model, status.connection_revision, None);
            for operation_id in [SPEECH_TRANSCRIBE, SPEECH_SYNTHESIZE, REALTIME_SESSION] {
                if operation_id == REALTIME_SESSION && !crate::realtime_operations::enabled(&state)
                {
                    continue;
                }
                if state.operation_enabled(operation_id)
                    && snapshot.operations.iter().any(|operation| {
                        operation.operation_id == operation_id && operation.available
                    })
                {
                    routes.push(InteractiveRoute {
                        model_ref: model.id.clone(),
                        model_name: model.name.clone(),
                        operation_id,
                        search: false,
                        structured: false,
                        image_output: false,
                        reasoning: false,
                        continuation: false,
                        inline_mimes: if operation_id == SPEECH_TRANSCRIBE {
                            vec!["audio/wav".into(), "audio/mpeg".into()]
                        } else if operation_id == REALTIME_SESSION {
                            vec!["audio/wav".into()]
                        } else {
                            Vec::new()
                        },
                    });
                }
            }
        }
    }
    Ok(routes)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractiveOperation {
    conversation_id: String,
    operation_id: String,
    model_ref: String,
    prompt: String,
    asset_ids: Vec<String>,
    search: bool,
    schema: Option<serde_json::Value>,
    image_output: bool,
    reasoning: Option<String>,
    #[serde(default)]
    continue_native: bool,
    language: Option<String>,
    voice: Option<String>,
}

enum Recipient {
    Native { entry: String, binding: String },
    Magpie { revision: i64 },
}

struct Frozen {
    bot: String,
    versions: ExpectedVersions,
    history_revision: i64,
    url: String,
    model: String,
    label: String,
    recipient: Recipient,
    created: Instant,
}

impl Frozen {
    fn check(&self, db: &Db, operation: &InteractiveOperation) -> Result<(), String> {
        if self.created.elapsed() > Duration::from_secs(1800) {
            return Err("操作确认已过期。".into());
        }
        let store = db.memory_store();
        let scope = store.scope(&self.bot).map_err(|error| error.to_string())?;
        if db.conversation_bot(&operation.conversation_id)? != self.bot
            || store.versions(&scope).map_err(|error| error.to_string())? != self.versions
            || db.conversation_history_revision(&operation.conversation_id)?
                != self.history_revision
        {
            return Err("会话或隐私设置已变化，请重新确认。".into());
        }
        let matches = match &self.recipient {
            Recipient::Native { entry, binding } => db.agent_operation_binding(entry)? == *binding,
            Recipient::Magpie { revision } => {
                db.magpie_config()?.revision == *revision
                    && db
                        .magpie_model_metadata(&self.url, &self.model)?
                        .is_some_and(|model| {
                            model_capabilities::resolve_magpie(&model, *revision, None)
                                .operations
                                .iter()
                                .any(|item| {
                                    item.operation_id == operation.operation_id && item.available
                                })
                        })
            }
        };
        if !matches {
            return Err("模型连接或能力已变化，请重新确认。".into());
        }
        for asset in &operation.asset_ids {
            db.attachment_for_ai(&operation.conversation_id, asset)?;
        }
        Ok(())
    }
}

fn freeze(state: &AppState, operation: &InteractiveOperation) -> Result<Frozen, String> {
    let magpie = if operation.operation_id == NATIVE_GENERATE {
        None
    } else {
        Some(state.magpie_status()?)
    };
    state.with_db(|db| {
        let bot = db.conversation_bot(&operation.conversation_id)?;
        let store = db.memory_store();
        let scope = store.scope(&bot).map_err(|error| error.to_string())?;
        let versions = store.versions(&scope).map_err(|error| error.to_string())?;
        let (url, model, label, recipient) = if let Some(status) = magpie {
            let url = status.url.ok_or("Magpie 目录不可用，请先刷新。")?;
            let model = status
                .models
                .into_iter()
                .find(|model| model.id == operation.model_ref)
                .ok_or("所选语音模型不在目录。")?;
            (
                url,
                model.id,
                model.name,
                Recipient::Magpie {
                    revision: status.connection_revision,
                },
            )
        } else {
            let entry = db
                .agent_models()?
                .into_iter()
                .find(|entry| {
                    entry.id == operation.model_ref
                        && entry.provider == "custom"
                        && native::is_native_url(&entry.base_url)
                })
                .ok_or("所选模型没有已配置的原生端点。")?;
            let binding = db.agent_operation_binding(&entry.id)?;
            (
                entry.base_url,
                entry.model_id,
                entry.name,
                Recipient::Native {
                    entry: entry.id,
                    binding,
                },
            )
        };
        let frozen = Frozen {
            versions,
            history_revision: db.conversation_history_revision(&operation.conversation_id)?,
            bot,
            url,
            model,
            label,
            recipient,
            created: Instant::now(),
        };
        frozen.check(db, operation)?;
        Ok(frozen)
    })
}

async fn read_asset(asset: &ScopedAttachment) -> Result<Vec<u8>, String> {
    let file = tokio::fs::File::open(&asset.path)
        .await
        .map_err(|_| "无法读取附件。")?;
    let mut bytes = Vec::new();
    file.take(asset.metadata.byte_size + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "无法读取附件。")?;
    if bytes.len() as u64 != asset.metadata.byte_size {
        return Err("附件已变化，请重新选择。".into());
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn run_interactive_model_operation(
    app: AppHandle,
    state: State<'_, AppState>,
    operation: InteractiveOperation,
) -> Result<String, String> {
    let kind = operation.operation_id.as_str();
    if kind == EXTERNAL_MCP && state.operation_enabled(kind) {
        return run_external_lookup(&app, &state, &operation).await;
    }
    if !matches!(
        kind,
        NATIVE_GENERATE | SPEECH_TRANSCRIBE | SPEECH_SYNTHESIZE | REALTIME_SESSION
    ) || !state.operation_enabled(kind)
        || kind == REALTIME_SESSION && !crate::realtime_operations::enabled(&state)
    {
        return Err("此实验性操作未启用。".into());
    }
    if operation.prompt.chars().count() > MAX_PROMPT
        || operation.asset_ids.len() > crate::attachments::MAX_ATTACHMENTS
        || (operation.prompt.trim().is_empty()
            && kind != SPEECH_TRANSCRIBE
            && operation.asset_ids.is_empty())
    {
        return Err("检查输入长度与附件数量。".into());
    }
    if operation.search && !state.operation_enabled(SEARCH_NATIVE)
        || operation.schema.is_some() && !state.operation_enabled(CHAT_STRUCTURED)
        || operation.image_output && !state.operation_enabled(NATIVE_IMAGE_OUTPUT)
        || operation.reasoning.is_some() && !state.operation_enabled(NATIVE_REASONING)
        || operation.image_output && operation.schema.is_some()
        || operation.continue_native
            && (kind != NATIVE_GENERATE
                || !state.operation_enabled(CONTINUATION)
                || !operation.asset_ids.is_empty())
    {
        return Err("所选操作参数未启用或不能同时使用。".into());
    }
    let frozen = freeze(&state, &operation)?;
    let previous = if operation.continue_native {
        let chain = state
            .native_continuations
            .get(&operation.conversation_id)
            .ok_or("没有可用的原生续接，请取消续接后开启新原生回合。")?;
        state.with_db(|db| chain.check(db, &operation, &frozen))?;
        Some(chain)
    } else {
        None
    };
    let assets = state.with_db(|db| {
        operation
            .asset_ids
            .iter()
            .map(|asset| db.attachment_for_ai(&operation.conversation_id, asset))
            .collect::<Result<Vec<_>, _>>()
    })?;
    let input_types = native_inline_mimes(&state);
    let valid_assets = match kind {
        NATIVE_GENERATE => assets
            .iter()
            .all(|asset| input_types.contains(&asset.metadata.media_type)),
        SPEECH_TRANSCRIBE => {
            assets.len() == 1
                && matches!(
                    assets[0].metadata.media_type.as_str(),
                    "audio/wav" | "audio/mpeg"
                )
        }
        REALTIME_SESSION => assets.len() == 1 && assets[0].metadata.media_type == "audio/wav",
        _ => assets.is_empty(),
    };
    if !valid_assets
        || assets
            .iter()
            .map(|asset| asset.metadata.byte_size)
            .sum::<u64>()
            > MAX_INPUT_BYTES
    {
        return Err("此路线不支持所选附件或附件超过大小上限。".into());
    }
    let names = assets
        .iter()
        .map(|asset| asset.metadata.name.as_str())
        .collect::<Vec<_>>()
        .join("、");
    confirm_operation(&app, "确认本次模型请求", format!(
        "操作：{kind}\n模型：{}\n接收方：{}\n附件：{}\n联网搜索：{}\n结构化输出：{}\n推理档位：{}\n音色：{}\n语言：{}\n原生续接：{}\n\n{}\n\n供应商可能对本次请求计费。",
        frozen.model, frozen.url, if names.is_empty() { "无" } else { &names },
        if operation.search { "开启" } else { "关闭" }, if operation.schema.is_some() { "开启" } else { "关闭" },
        operation.reasoning.as_deref().unwrap_or("默认"), operation.voice.as_deref().unwrap_or("默认"),
        operation.language.as_deref().unwrap_or("默认"),
        previous.as_ref().map_or_else(|| "无".into(), |chain| format!("发送此前 {} 轮原生上下文及供应商签名", chain.wire.turns())),
        operation.prompt,
    )).await?;
    let key = state.with_db(|db| {
        frozen.check(db, &operation)?;
        match &frozen.recipient {
            Recipient::Native { entry, .. } => Ok(db.agent_model_config(entry)?.api_key),
            Recipient::Magpie { .. } => db.magpie_config()?.agent_key(&frozen.url),
        }
    })?;
    let mut gate = |poll: &mut dyn FnMut() -> crate::api::SendPoll| {
        state.with_db(|db| {
            frozen.check(db, &operation)?;
            if let Some(chain) = &previous {
                chain.check(db, &operation, &frozen)?;
            }
            Ok(poll())
        })
    };
    let cancel = state.media_shutdown.child_token();
    let mut continuation = None;
    let (parts, metadata, truncated) = if kind == NATIVE_GENERATE {
        let mut inputs = Vec::with_capacity(assets.len() + 1);
        if !operation.prompt.trim().is_empty() {
            inputs.push(NativeInput::Text(operation.prompt.clone()));
        }
        for asset in &assets {
            inputs.push(NativeInput::Inline {
                mime: asset.metadata.media_type.clone(),
                bytes: read_asset(asset).await?,
            });
        }
        let endpoint = Endpoint {
            url: frozen.url.clone(),
            model: frozen.model.clone(),
            key,
            label: frozen.label.clone(),
        };
        let config = NativeRequestConfig {
            search: operation.search,
            response_schema: operation.schema.clone(),
            reasoning: operation.reasoning.clone(),
            allowed_inline_mime: Some(input_types),
            output_modalities: if operation.image_output {
                vec!["TEXT".into(), "IMAGE".into()]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        let result = if state.operation_enabled(CONTINUATION) && assets.is_empty() {
            let (result, retained) = native::generate_native_continuing(
                &endpoint,
                &inputs,
                &config,
                previous.as_deref().map(|chain| &chain.wire),
                &cancel,
                &mut gate,
            )
            .await?;
            continuation = retained;
            result
        } else {
            native::generate_native_checked(
                &endpoint, None, &inputs, None, &config, &cancel, &mut gate,
            )
            .await?
        };
        project_native_output(result)
    } else if kind == REALTIME_SESSION {
        let bytes = read_asset(&assets[0]).await?;
        let pcm = crate::realtime_operations::wav_pcm(&bytes)?;
        let route = SpeechRoute {
            base_url: frozen.url.clone(),
            key,
            model: frozen.model.clone(),
        };
        let mut gate = |poll: &mut dyn FnMut()| {
            state.with_db(|db| {
                frozen.check(db, &operation)?;
                poll();
                Ok(())
            })
        };
        let parts =
            crate::realtime_operations::run_recording(&route, pcm, &cancel, &mut gate).await?;
        (parts, models::NativeMessageMetadata::default(), false)
    } else {
        let route = SpeechRoute {
            base_url: frozen.url.clone(),
            key,
            model: frozen.model.clone(),
        };
        let part = if kind == SPEECH_TRANSCRIBE {
            let asset = &assets[0];
            let bytes = read_asset(asset).await?;
            let audio = SpeechAudio {
                mime: &asset.metadata.media_type,
                bytes: &bytes,
            };
            let result = speech::transcribe_checked(
                &route,
                Some(audio),
                operation.language.as_deref().unwrap_or(""),
                &cancel,
                &mut gate,
            )
            .await?;
            models::NativeOutputPart::Text(
                result
                    .segments
                    .into_iter()
                    .map(|segment| match (segment.start_ms, segment.end_ms) {
                        (Some(start), Some(end)) => format!(
                            "[{:.2}–{:.2} 秒] {}",
                            start as f64 / 1000.0,
                            end as f64 / 1000.0,
                            segment.text
                        ),
                        _ => segment.text,
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        } else {
            let voice = operation.voice.as_deref();
            let audio = if state.operation_enabled("speech.sse") {
                speech::synthesize_event_stream_checked(
                    &route,
                    &operation.prompt,
                    voice,
                    &cancel,
                    &mut gate,
                )
                .await?
            } else {
                speech::synthesize_checked(&route, &operation.prompt, voice, &cancel, &mut gate)
                    .await?
            };
            models::NativeOutputPart::Audio {
                media_type: audio.media_type,
                bytes: audio.bytes,
            }
        };
        (vec![part], models::NativeMessageMetadata::default(), false)
    };
    state.with_db(|db| {
        frozen.check(db, &operation)?;
        if let Some(chain) = &previous {
            chain.check(db, &operation, &frozen)?;
        }
        let text = if operation.prompt.trim().is_empty() {
            kind
        } else {
            &operation.prompt
        };
        let last_reply = db.commit_native_turn_with_output(
            &operation.conversation_id,
            &frozen.bot,
            &frozen.label,
            text,
            &operation.asset_ids,
            &models::NativeOutput {
                parts,
                metadata,
                status: if truncated {
                    models::NativeTurnStatus::Truncated
                } else {
                    models::NativeTurnStatus::Complete
                },
            },
        )?;
        if kind == NATIVE_GENERATE {
            let revision = db.conversation_history_revision(&operation.conversation_id)?;
            if !db.native_output_available(&operation.conversation_id, &last_reply).unwrap_or(false) {
                continuation = None;
            }
            state.native_continuations.replace(
                &operation.conversation_id,
                continuation.map(|wire| NativeChain {
                    wire,
                    bot: frozen.bot,
                    versions: frozen.versions,
                    revision,
                    last_reply: last_reply.clone(),
                    saved: Instant::now(),
                }),
            );
        }
        Ok(last_reply)
    })
}

fn configured_mcp() -> Result<crate::external_mcp::ExternalMcp, String> {
    let url = std::env::var("HINO_EXTERNAL_MCP_URL").map_err(|_| "未配置外部 MCP 接收方。")?;
    let tool = std::env::var("HINO_EXTERNAL_MCP_TOOL").map_err(|_| "未配置外部 MCP 查询工具。")?;
    crate::external_mcp::ExternalMcp::new(
        &url,
        &tool,
        std::env::var("HINO_EXTERNAL_MCP_TOKEN").ok(),
    )
}

async fn run_external_lookup(
    app: &AppHandle,
    state: &AppState,
    operation: &InteractiveOperation,
) -> Result<String, String> {
    if operation.model_ref != EXTERNAL_MCP
        || !operation.asset_ids.is_empty()
        || operation.search
        || operation.schema.is_some()
        || operation.image_output
        || operation.reasoning.is_some()
        || operation.voice.is_some()
        || operation.continue_native
        || operation.language.is_some()
    {
        return Err("外部 MCP 仅接收本次确认的查询文字。".into());
    }
    let server = configured_mcp()?;
    let lookup = server.lookup(&operation.prompt)?;
    let current = |db: &Db| {
        let bot = db.conversation_bot(&operation.conversation_id)?;
        let store = db.memory_store();
        let scope = store.scope(&bot).map_err(|error| error.to_string())?;
        let versions = store.versions(&scope).map_err(|error| error.to_string())?;
        Ok((
            bot,
            versions,
            db.conversation_history_revision(&operation.conversation_id)?,
        ))
    };
    let bind = state.with_db(current)?;
    let created = Instant::now();
    confirm_operation(app, "确认发送外部查询", lookup.summary()).await?;
    let check = |db: &Db| -> Result<(), String> {
        if created.elapsed() > Duration::from_secs(1800) || current(db)? != bind {
            return Err("会话、隐私设置或确认时间已变化，请重试。".into());
        }
        Ok(())
    };
    let mut gate = |poll: &mut dyn FnMut() -> crate::api::SendPoll| {
        state.with_db(|db| {
            check(db)?;
            Ok(poll())
        })
    };
    let result = lookup
        .execute(true, &state.media_shutdown, &mut gate)
        .await?;
    state.with_db(|db| {
        check(db)?;
        db.commit_native_turn_with_output(
            &operation.conversation_id,
            &bind.0,
            "外部 MCP",
            &operation.prompt,
            &[],
            &models::NativeOutput {
                parts: vec![models::NativeOutputPart::Text(result)],
                ..Default::default()
            },
        )
    })
}

fn project_native_output(
    result: native::NativeResponse,
) -> (
    Vec<models::NativeOutputPart>,
    models::NativeMessageMetadata,
    bool,
) {
    use models::{
        NativeMessageMetadata, NativeOutputPart, NativeSource, NativeStructuredStatus as Status,
        NativeUsage,
    };
    let parts = result
        .parts
        .into_iter()
        .filter_map(|part| match part {
            NativePart::Text(text) => Some(NativeOutputPart::Text(text)),
            NativePart::InlineMedia { mime, bytes } if mime.starts_with("image/") => {
                Some(NativeOutputPart::Image {
                    media_type: mime,
                    bytes,
                })
            }
            NativePart::InlineMedia { mime, bytes } if mime.starts_with("audio/") => {
                Some(NativeOutputPart::Audio {
                    media_type: mime,
                    bytes,
                })
            }
            _ => None,
        })
        .collect();
    let metadata = NativeMessageMetadata {
        search_queries: result.grounding.search_queries,
        sources: result
            .grounding
            .sources
            .into_iter()
            .map(|url| NativeSource { url, title: None })
            .collect(),
        usage: result
            .usage
            .map(|(input_tokens, output_tokens)| NativeUsage {
                input_tokens,
                output_tokens,
            }),
        structured: result.structured.map(|structure| match structure {
            Ok(_) => Status::Valid,
            Err(native::StructuredIssue::InvalidSchema) => Status::InvalidSchema,
            Err(native::StructuredIssue::Partial) => Status::Partial,
            Err(native::StructuredIssue::TextInstead) => Status::TextInstead,
            Err(native::StructuredIssue::MalformedJson) => Status::MalformedJson,
            Err(native::StructuredIssue::SchemaMismatch) => Status::SchemaMismatch,
        }),
    };
    (
        parts,
        metadata,
        result.finish == native::NativeFinish::Truncated,
    )
}

#[tauri::command]
pub fn get_native_output(
    state: State<'_, AppState>,
    conversation_id: String,
    message_id: String,
    asset_id: String,
) -> Result<models::NativeMessageAsset, String> {
    state.with_db(|db| db.native_message_asset(&conversation_id, &message_id, &asset_id))
}
