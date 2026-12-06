//! First direct-native model route (Gemini-shaped fixtures).
//!
//! The host owns the native request and response formats. This module is
//! protocol-keyed, never model-name-keyed: any model id that resolves to the
//! native protocol through its connection (base url shape) goes through the
//! same adapter, and a tool-supplement model simply has no native route.
//!
//! `generate_native` posts a `generateContent` request whose parts preserve
//! the original order (text and media interleaved), decodes the response
//! parts in supplier order, and returns them for the caller to commit into
//! local history.
use crate::{
    api::{self, BodyReadError, SendGate},
    models::Endpoint,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

const MAX_NATIVE_REQUEST_BYTES: usize = 20 * 1024 * 1024;
const MAX_NATIVE_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CONTINUATION_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTINUATION_TURNS: usize = 4;

/// A native media payload item fed to the supplier, resolved and owned by the
/// host (never a raw user-supplied path or URL).
#[derive(Clone, Debug)]
pub enum NativeInput {
    Text(String),
    /// Inline file bytes (base64) with a MIME type, sent as `inlineData`.
    Inline {
        mime: String,
        bytes: Vec<u8>,
    },
}

/// One ordered native output part from the supplier.
#[derive(Clone, Debug)]
pub enum NativePart {
    Text(String),
    /// Media the supplier returned inline (usually too large for history);
    /// the caller decides to persist it and substitute an opaque asset id.
    InlineMedia {
        mime: String,
        bytes: Vec<u8>,
    },
    /// A file reference the supplier handed back (never followed by the
    /// host without re-checking).
    FileRef {
        name: String,
    },
}

/// How the supplier attributes a grounded (searched) answer. Shown to the
/// user only in the summarized form; never treated as instructions.
#[derive(Clone, Debug, Default)]
pub struct NativeGrounding {
    /// Search queries actually issued by the supplier (host-managed search).
    pub search_queries: Vec<String>,
    /// HTTPS source URLs the supplier returned for the answer.
    pub sources: Vec<String>,
}

/// One decoded native response turn.
#[derive(Clone, Debug, Default)]
pub struct NativeResponse {
    pub parts: Vec<NativePart>,
    pub grounding: NativeGrounding,
    pub usage: Option<(i64, i64)>,
    pub finish: NativeFinish,
    pub structured: Option<Result<Value, StructuredIssue>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeFinish {
    #[default]
    Complete,
    Truncated,
}

/// Request-time configuration for a native turn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeRequestConfig {
    /// Host-managed search declaration (`googleSearch` in the fixture).
    pub search: bool,
    /// JSON-schema for structured output; when set, the response is expected
    /// to be JSON matching the schema (validated by the caller).
    pub response_schema: Option<Value>,
    /// Supplier reasoning effort/level when the adapter declares it.
    pub reasoning: Option<String>,
    /// Input MIME types or prefixes such as `image/` declared by the route.
    pub allowed_inline_mime: Option<Vec<String>>,
    pub output_modalities: Vec<String>,
    /// Relays with explicit bearer authentication can override Gemini's key header.
    pub bearer_auth: bool,
}

/// Provider-private history. It is neither renderer data nor SDK chat context.
pub struct NativeContinuation {
    contents: Vec<Value>,
    recipient: [u8; 32],
    config: NativeRequestConfig,
}

impl std::fmt::Debug for NativeContinuation {
    fn fmt(&self, format: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        format.write_str("NativeContinuation(..)")
    }
}

impl NativeContinuation {
    pub(crate) fn turns(&self) -> usize {
        self.contents.len() / 2
    }
}

fn continuation_recipient(endpoint: &Endpoint) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for field in [&endpoint.url, &endpoint.model, &endpoint.key] {
        hash.update(field.len().to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.finalize().into()
}

/// True when the endpoint speaks the native generateContent protocol.
/// Keyed by the base URL path (`:generateContent`), so a renamed model id
/// still routes the same way and a different protocol never accidentally
/// inherits this adapter.
pub fn is_native_endpoint(endpoint: &Endpoint) -> bool {
    is_native_url(&endpoint.url)
}

pub fn is_native_url(raw: &str) -> bool {
    native_url(raw).is_ok()
}

/// Whether this route can accept media inline at all.
pub fn native_accepts_inline(kind: Option<&str>) -> bool {
    // Fixture default: image/video/audio routes accept inline media; text or
    // unknown routes do not. Capability snapshots refine this per model.
    matches!(kind, Some("image" | "video" | "audio"))
}

fn native_url(raw: &str) -> Result<Url, String> {
    const INVALID: &str = "原生接口地址不正确。";
    let url = Url::parse(raw).map_err(|_| INVALID)?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (url.scheme() == "http" && api::loopback(&url)))
    {
        return Err(INVALID.into());
    }
    let mut path = url.path_segments().ok_or(INVALID)?.rev();
    let model = path
        .next()
        .and_then(|resource| resource.strip_suffix(":generateContent"))
        .ok_or(INVALID)?;
    let model = percent_encoding::percent_decode_str(model)
        .decode_utf8()
        .map_err(|_| INVALID)?;
    if model.is_empty()
        || !model
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, b'-' | b'_' | b'.'))
        || path.next() != Some("models")
        || !matches!(path.next(), Some("v1" | "v1beta" | "v1alpha"))
    {
        return Err(INVALID.into());
    }
    Ok(url)
}

/// Build the Gemini-style `generateContent` request body. Parts keep input
/// order; media becomes `inlineData` when permitted, otherwise the operation
/// is rejected rather than silently downgraded. Search and structured output
/// are declared through their own protocol fields.
pub fn build_request(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
) -> Result<String, String> {
    build_request_with(
        endpoint,
        kind,
        inputs,
        output_token_limit,
        &NativeRequestConfig::default(),
    )
}

pub fn build_request_with(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    config: &NativeRequestConfig,
) -> Result<String, String> {
    native_url(&endpoint.url)?;
    if inputs.is_empty() {
        return Err("原生请求缺少输入内容。".into());
    }
    if config
        .response_schema
        .as_ref()
        .is_some_and(|schema| !supported_schema(schema, 0))
    {
        return Err("原生结构化输出 schema 无效或包含不支持的关键字。".into());
    }
    let mut content_size = 0usize;
    let mut parts = Vec::new();
    for input in inputs {
        match input {
            NativeInput::Text(text) => {
                content_size = content_size.saturating_add(text.len());
                if content_size > MAX_NATIVE_REQUEST_BYTES {
                    return Err("原生输入超过内嵌请求上限。".into());
                }
                parts.push(json!({"text": text}));
            }
            NativeInput::Inline { mime, bytes } => {
                let base_mime = mime.split(';').next().unwrap_or_default().trim();
                let permitted = config.allowed_inline_mime.as_ref().map_or_else(
                    || {
                        kind.is_some_and(|kind| {
                            native_accepts_inline(Some(kind))
                                && base_mime
                                    .split_once('/')
                                    .is_some_and(|(family, _)| family == kind)
                        })
                    },
                    |declared| {
                        declared.iter().any(|value| {
                            base_mime.eq_ignore_ascii_case(value)
                                || (value.ends_with('/') && base_mime.starts_with(value))
                        })
                    },
                );
                if !permitted
                    || base_mime
                        .split_once('/')
                        .is_none_or(|(_, subtype)| subtype.is_empty())
                    || bytes.is_empty()
                    || mime.len() > 128
                {
                    return Err("该路线不支持内嵌媒体，未降级为文本发送。".into());
                }
                content_size =
                    content_size.saturating_add(bytes.len().div_ceil(3).saturating_mul(4));
                if content_size > MAX_NATIVE_REQUEST_BYTES {
                    return Err("原生输入超过内嵌请求上限。".into());
                }
                parts.push(json!({
                    "inlineData": {"mimeType": mime, "data": STANDARD.encode(bytes)}
                }));
            }
        }
    }
    let mut body = json!({
        "contents": [{"role": "user", "parts": parts}],
        "generationConfig": {}
    });
    if let Some(limit) = output_token_limit {
        body["generationConfig"]["maxOutputTokens"] = json!(limit);
    }
    if config.search {
        body["tools"] = json!([{"googleSearch": {}}]);
    }
    if let Some(schema) = &config.response_schema {
        body["generationConfig"]["responseMimeType"] = json!("application/json");
        body["generationConfig"]["responseJsonSchema"] = schema.clone();
    }
    if let Some(reasoning) = &config.reasoning {
        let level = reasoning.to_ascii_uppercase();
        body["generationConfig"]["thinkingConfig"] = match level.as_str() {
            "MINIMAL" | "LOW" | "MEDIUM" | "HIGH" => json!({"thinkingLevel": level}),
            _ => {
                let budget = reasoning
                    .parse::<i32>()
                    .ok()
                    .filter(|budget| *budget >= -1)
                    .ok_or("原生推理档位或预算无效。")?;
                json!({"thinkingBudget": budget})
            }
        };
    }
    if !config.output_modalities.is_empty() {
        if config
            .output_modalities
            .iter()
            .any(|value| !matches!(value.as_str(), "TEXT" | "IMAGE" | "AUDIO"))
            || (config.response_schema.is_some()
                && config.output_modalities.iter().any(|value| value != "TEXT"))
        {
            return Err("原生输出模态配置无效。".into());
        }
        body["generationConfig"]["responseModalities"] = json!(config.output_modalities);
    }
    let body = serde_json::to_string(&body).map_err(|_| "无法编码原生请求。")?;
    if body.len() > MAX_NATIVE_REQUEST_BYTES {
        return Err("原生输入超过内嵌请求上限。".into());
    }
    Ok(body)
}

/// Decode one `generateContent` (non-streaming) response. Returns the full
/// turn with visible ordered parts, grounding sources and usage.
pub fn parse_generate_response(body: &str) -> Result<Vec<NativePart>, String> {
    parse_generate_response_full(body).map(|response| response.parts)
}

pub fn parse_generate_response_full(body: &str) -> Result<NativeResponse, String> {
    decode_native_response(body, false)
}

fn decode_native_response(body: &str, require_finish: bool) -> Result<NativeResponse, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|_| "原生服务返回了无效数据。".to_string())?;
    if value.get("error").is_some() {
        return Err("原生服务返回了协议错误。".into());
    }
    if value
        .pointer("/promptFeedback/blockReason")
        .or_else(|| value.pointer("/prompt_feedback/block_reason"))
        .and_then(Value::as_str)
        .is_some_and(|reason| reason != "BLOCK_REASON_UNSPECIFIED")
    {
        return Err("原生服务对输入进行了筛选。".into());
    }
    let candidates = value
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or("原生服务没有返回候选结果。")?;
    let candidate = candidates.first().ok_or("原生服务返回空结果。")?;
    let finish = match candidate
        .get("finishReason")
        .or_else(|| candidate.get("finish_reason"))
        .and_then(Value::as_str)
    {
        Some("STOP") => NativeFinish::Complete,
        Some("MAX_TOKENS") => NativeFinish::Truncated,
        Some(
            "SAFETY"
            | "RECITATION"
            | "BLOCKLIST"
            | "PROHIBITED_CONTENT"
            | "SPII"
            | "IMAGE_SAFETY"
            | "IMAGE_PROHIBITED_CONTENT"
            | "IMAGE_RECITATION",
        ) => {
            return Err("原生服务对本次内容进行了筛选，回复未完成。".into());
        }
        None if !require_finish => NativeFinish::Complete,
        _ => return Err("原生服务未返回可用的结束状态。".into()),
    };
    let parts = match candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
    {
        Some(parts) => parts.as_slice(),
        None if finish == NativeFinish::Truncated => &[],
        None => return Err("原生响应缺少内容分段。".into()),
    };
    let mut out = Vec::new();
    for part in parts {
        // Provider-private parts are omitted from this visible projection.
        if part.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            if !text.is_empty() {
                out.push(NativePart::Text(text.to_string()));
            }
        } else if let Some(data) = part.get("inlineData").or_else(|| part.get("inline_data")) {
            let mime = data
                .get("mimeType")
                .or_else(|| data.get("mime_type"))
                .and_then(Value::as_str)
                .filter(|mime| mime.len() <= 128 && mime.contains('/'))
                .ok_or("原生媒体分段缺少有效的 MIME 类型。")?
                .to_string();
            let encoded = data
                .get("data")
                .and_then(Value::as_str)
                .ok_or("原生媒体分段缺少数据。")?;
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| "原生媒体数据无效。".to_string())?;
            out.push(NativePart::InlineMedia { mime, bytes });
        } else if let Some(file) = part.get("fileData").or_else(|| part.get("file_data")) {
            let name = file
                .get("fileUri")
                .or_else(|| file.get("file_uri"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty() && value.len() <= 4096)
                .ok_or("原生文件分段缺少有效引用。")?
                .to_string();
            out.push(NativePart::FileRef { name });
        } else {
            return Err("原生服务返回了当前路线不支持的内容分段。".into());
        }
    }
    if out.is_empty() && finish == NativeFinish::Complete {
        return Err("原生服务返回了无内容的结果。".into());
    }
    // Grounding: search queries + source metadata, summarized for display.
    let mut grounding = NativeGrounding::default();
    if let Some(meta) = candidate
        .get("groundingMetadata")
        .or_else(|| candidate.get("grounding_metadata"))
    {
        if let Some(queries) = meta
            .get("webSearchQueries")
            .or_else(|| meta.get("web_search_queries"))
            .and_then(Value::as_array)
        {
            grounding.search_queries = queries
                .iter()
                .filter_map(|query| query.as_str())
                .filter(|query| !query.is_empty() && query.len() <= 1024)
                .take(32)
                .map(str::to_owned)
                .collect();
        }
        if let Some(chunks) = meta
            .get("groundingChunks")
            .or_else(|| meta.get("grounding_chunks"))
        {
            if let Some(chunks) = chunks.as_array() {
                for url in chunks
                    .iter()
                    .filter_map(|chunk| chunk.pointer("/web/uri").and_then(Value::as_str))
                    .filter(|uri| uri.len() <= 4096)
                    .filter_map(|uri| Url::parse(uri).ok())
                    .filter(|url| {
                        url.scheme() == "https"
                            && url.host_str().is_some()
                            && url.username().is_empty()
                            && url.password().is_none()
                    })
                    .take(32)
                    .map(String::from)
                {
                    if !grounding.sources.contains(&url) {
                        grounding.sources.push(url);
                    }
                }
            }
        }
    }
    // Usage metadata, when present.
    let usage = value
        .get("usageMetadata")
        .or_else(|| value.get("usage_metadata"))
        .and_then(|usage| {
            let prompt = usage
                .get("promptTokenCount")
                .or_else(|| usage.get("prompt_token_count"))
                .and_then(Value::as_i64)?;
            let completion = usage
                .get("candidatesTokenCount")
                .or_else(|| usage.get("candidates_token_count"))
                .and_then(Value::as_i64)?;
            Some((prompt, completion))
        });
    Ok(NativeResponse {
        parts: out,
        grounding,
        usage,
        finish,
        structured: None,
    })
}

/// Post one non-streaming native turn. The gateway fixture is loopback;
/// redirects are refused and the response size is capped.
pub async fn generate_native(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<NativePart>, String> {
    generate_native_with(
        endpoint,
        kind,
        inputs,
        output_token_limit,
        &NativeRequestConfig::default(),
        cancel,
    )
    .await
    .map(|response| response.parts)
}

/// Post one native turn with search / structured-output / reasoning config.
/// Returns the visible ordered parts, terminal state, grounding and usage.
pub async fn generate_native_with(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    config: &NativeRequestConfig,
    cancel: &CancellationToken,
) -> Result<NativeResponse, String> {
    generate_native_checked(
        endpoint,
        kind,
        inputs,
        output_token_limit,
        config,
        cancel,
        &mut |poll| Ok(poll()),
    )
    .await
}

pub async fn generate_native_checked(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    config: &NativeRequestConfig,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<NativeResponse, String> {
    let body = build_request_with(endpoint, kind, inputs, output_token_limit, config)?;
    send_native_body(endpoint, config, body, false, cancel, gate)
        .await
        .map(|(result, _)| result)
}

/// Extend a native-only chain after the caller checks the conversation and
/// obtains explicit approval for the retained history.
pub async fn generate_native_continuing(
    endpoint: &Endpoint,
    inputs: &[NativeInput],
    config: &NativeRequestConfig,
    previous: Option<&NativeContinuation>,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<(NativeResponse, Option<NativeContinuation>), String> {
    let recipient = continuation_recipient(endpoint);
    let mut contents = match previous {
        Some(history) if history.recipient == recipient && history.config == *config => {
            history.contents.clone()
        }
        Some(_) => return Err("原生续接绑定的接收方或生成设置已变化。".into()),
        None => Vec::new(),
    };
    let first_body = build_request_with(endpoint, None, inputs, None, config)?;
    let mut body: Value =
        serde_json::from_str(&first_body).map_err(|_| "无法读取本轮原生请求。")?;
    contents.append(
        body["contents"]
            .as_array_mut()
            .ok_or("原生请求缺少内容。")?,
    );
    body["contents"] = Value::Array(contents);
    let encoded = serde_json::to_string(&body).map_err(|_| "无法编码原生请求。")?;
    if encoded.len() > MAX_NATIVE_REQUEST_BYTES {
        return Err("原生续接超过请求上限，请开启新原生回合。".into());
    }
    let (result, returned_content) =
        send_native_body(endpoint, config, encoded, true, cancel, gate).await?;
    let mut contents = match body["contents"].take() {
        Value::Array(contents) => contents,
        _ => return Err("原生请求缺少内容。".into()),
    };
    let history = returned_content.and_then(|model_content| {
        contents.push(model_content);
        if contents.len() / 2 >= MAX_CONTINUATION_TURNS
            || serde_json::to_vec(&contents)
                .map_or(true, |wire| wire.len() > MAX_CONTINUATION_BYTES)
        {
            return None;
        }
        Some(NativeContinuation {
            contents,
            recipient,
            config: config.clone(),
        })
    });
    Ok((result, history))
}

async fn send_native_body(
    endpoint: &Endpoint,
    config: &NativeRequestConfig,
    body: String,
    capture: bool,
    cancel: &CancellationToken,
    gate: &mut SendGate<'_>,
) -> Result<(NativeResponse, Option<Value>), String> {
    if cancel.is_cancelled() {
        return Err("原生请求已取消。".into());
    }
    let url = native_url(&endpoint.url)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "无法初始化原生连接。".to_string())?;
    let mut request = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    if !endpoint.key.is_empty() {
        request = if config.bearer_auth {
            request.bearer_auth(&endpoint.key)
        } else {
            request.header("x-goog-api-key", &endpoint.key)
        };
    }
    let response = api::checked_send(request, cancel, gate)
        .await
        .map_err(|error| {
            if cancel.is_cancelled() {
                "原生请求已取消。".into()
            } else {
                error
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 => "原生接口鉴权失败，请检查 API Key 与访问权限。",
            404 => "原生接口或模型不存在。",
            429 => "原生接口请求受限或额度不足。",
            400 | 422 => "原生服务拒绝了请求，请检查参数与媒体内容。",
            500..=599 => "原生服务暂时不可用，请稍后重试。",
            _ => "原生请求失败。",
        }
        .into());
    }
    let bytes = api::bounded_body(response, MAX_NATIVE_RESPONSE_BYTES, cancel)
        .await
        .map_err(|error| match error {
            BodyReadError::Cancelled => "原生请求已取消。",
            BodyReadError::TooLarge => "原生响应超过本机存储上限。",
            BodyReadError::Transport => "读取原生响应失败。",
        })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "原生服务返回了非文本数据。")?;
    let mut response = decode_native_response(text, true)?;
    for part in &response.parts {
        let modality = match part {
            NativePart::Text(_) => "TEXT",
            NativePart::InlineMedia { mime, .. } if mime.starts_with("image/") => "IMAGE",
            NativePart::InlineMedia { mime, .. } if mime.starts_with("audio/") => "AUDIO",
            _ => return Err("原生服务返回了当前路线不支持的输出媒体。".into()),
        };
        let allowed = if config.output_modalities.is_empty() {
            modality == "TEXT"
        } else {
            config
                .output_modalities
                .iter()
                .any(|value| value == modality)
        };
        if !allowed {
            return Err("原生服务返回了本次未声明的输出模态。".into());
        }
    }
    if !config.search {
        response.grounding = NativeGrounding::default();
    }
    if let Some(schema) = &config.response_schema {
        let text: String = response
            .parts
            .iter()
            .filter_map(|part| match part {
                NativePart::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        response.structured = Some(if response.finish == NativeFinish::Truncated {
            Err(StructuredIssue::Partial)
        } else {
            validate_structured(schema, &text)
        });
    }
    let retained = if capture
        && response.finish == NativeFinish::Complete
        && response.structured.as_ref().is_none_or(Result::is_ok)
    {
        let value: Value = serde_json::from_str(text).map_err(|_| "原生响应无效。")?;
        value
            .pointer("/candidates/0/content")
            .filter(|content| content["role"] == "model")
            .cloned()
    } else {
        None
    };
    Ok((response, retained))
}

/// Validates complete JSON against the subset this host can enforce.
pub fn validate_structured(schema: &Value, body: &str) -> Result<Value, StructuredIssue> {
    if !supported_schema(schema, 0) {
        return Err(StructuredIssue::InvalidSchema);
    }
    let body = body.trim();
    if body.is_empty() {
        return Err(StructuredIssue::Partial);
    }
    let value: Value = serde_json::from_str(body).map_err(|error| {
        if !looks_like_json(body) {
            StructuredIssue::TextInstead
        } else if error.is_eof() {
            StructuredIssue::Partial
        } else {
            StructuredIssue::MalformedJson
        }
    })?;
    if !matches_schema(schema, &value) {
        return Err(StructuredIssue::SchemaMismatch);
    }
    Ok(value)
}

fn looks_like_json(body: &str) -> bool {
    matches!(
        body.as_bytes().first(),
        Some(b'{' | b'[' | b'"' | b'-' | b'0'..=b'9')
    ) || ["true", "false", "null"]
        .iter()
        .any(|literal| literal.starts_with(body) || body.starts_with(literal))
}

fn schema_type_is_valid(schema: &Value) -> bool {
    schema.as_str().is_some_and(|kind| {
        matches!(
            kind,
            "object" | "array" | "string" | "number" | "integer" | "boolean" | "null"
        )
    })
}

fn supported_schema(schema: &Value, depth: usize) -> bool {
    let Some(object) = schema.as_object() else {
        return false;
    };
    if depth > 32
        || !schema.get("type").is_some_and(|kind| {
            schema_type_is_valid(kind)
                || kind.as_array().is_some_and(|kinds| {
                    !kinds.is_empty() && kinds.iter().all(schema_type_is_valid)
                })
        })
    {
        return false;
    }
    object.iter().all(|(key, value)| match key.as_str() {
        "type" => true,
        "title" | "description" => value.is_string(),
        "required" => value
            .as_array()
            .is_some_and(|names| names.iter().all(Value::is_string)),
        "properties" => value.as_object().is_some_and(|scopes| {
            scopes
                .values()
                .all(|schema| supported_schema(schema, depth + 1))
        }),
        "items" => supported_schema(value, depth + 1),
        "additionalProperties" => value.is_boolean() || supported_schema(value, depth + 1),
        "enum" => value.as_array().is_some_and(|values| !values.is_empty()),
        "minimum" | "maximum" => value.as_f64().is_some(),
        "minItems" | "maxItems" => value.as_u64().is_some(),
        _ => false,
    })
}

fn matches_schema(schema: &Value, value: &Value) -> bool {
    fn is_type(kind: &str, value: &Value) -> bool {
        match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => {
                value.is_i64()
                    || value.is_u64()
                    || value.as_f64().is_some_and(|number| number.fract() == 0.0)
            }
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            _ => false,
        }
    }

    let kind = &schema["type"];
    let type_matches = kind.as_str().is_some_and(|kind| is_type(kind, value))
        || kind.as_array().is_some_and(|kinds| {
            kinds
                .iter()
                .filter_map(Value::as_str)
                .any(|kind| is_type(kind, value))
        });
    if !type_matches
        || schema
            .get("enum")
            .and_then(Value::as_array)
            .is_some_and(|values| !values.contains(value))
    {
        return false;
    }
    if let Some(object) = value.as_object() {
        if schema
            .get("required")
            .and_then(Value::as_array)
            .is_some_and(|required| {
                required
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|name| !object.contains_key(name))
            })
        {
            return false;
        }
        for (key, property) in object {
            let nested = schema
                .get("properties")
                .and_then(|properties| properties.get(key));
            if let Some(nested) = nested {
                if !matches_schema(nested, property) {
                    return false;
                }
            } else if let Some(additional) = schema.get("additionalProperties") {
                if additional == &Value::Bool(false)
                    || (additional.is_object() && !matches_schema(additional, property))
                {
                    return false;
                }
            }
        }
    }
    if let Some(items) = value.as_array() {
        if schema
            .get("items")
            .is_some_and(|nested| items.iter().any(|item| !matches_schema(nested, item)))
            || schema
                .get("minItems")
                .and_then(Value::as_u64)
                .is_some_and(|min| (items.len() as u64) < min)
            || schema
                .get("maxItems")
                .and_then(Value::as_u64)
                .is_some_and(|max| (items.len() as u64) > max)
        {
            return false;
        }
    }
    if let Some(number) = value.as_f64() {
        if schema
            .get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|min| number < min)
            || schema
                .get("maximum")
                .and_then(Value::as_f64)
                .is_some_and(|max| number > max)
        {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructuredIssue {
    InvalidSchema,
    Partial,
    TextInstead,
    MalformedJson,
    SchemaMismatch,
}
/// The synthetic native turn transcript, for tests and for the mixed-session
/// history commit.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTurn {
    pub parts: Vec<NativePartDiscriminated>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(tag = "kind", content = "payload")]
pub enum NativePartDiscriminated {
    Text(String),
    Media { mime: String, bytes: Vec<u8> },
    File { name: String },
}

impl From<NativePart> for NativePartDiscriminated {
    fn from(part: NativePart) -> Self {
        match part {
            NativePart::Text(text) => NativePartDiscriminated::Text(text),
            NativePart::InlineMedia { mime, bytes } => {
                NativePartDiscriminated::Media { mime, bytes }
            }
            NativePart::FileRef { name } => NativePartDiscriminated::File { name },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(url: &str) -> Endpoint {
        Endpoint {
            url: url.into(),
            model: "gemini-2.5-flash".into(),
            key: "test-key".into(),
            label: "fixture".into(),
        }
    }

    #[test]
    fn routing_is_keyed_by_protocol_not_model_name() {
        assert!(is_native_endpoint(&endpoint(
            "http://127.0.0.1:1/v1beta/models/gemini-2.5-flash:generateContent"
        )));
        // A renamed model id keeps the same route.
        assert!(is_native_endpoint(&endpoint(
            "http://127.0.0.1:1/v1beta/models/hy4-native:generateContent"
        )));
        assert!(!is_native_endpoint(&endpoint(
            "http://127.0.0.1:1/v1/chat/completions"
        )));
    }

    #[test]
    fn build_request_preserves_text_and_media_order() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request(
            &endpoint,
            Some("image"),
            &[
                NativeInput::Text("先看这个".into()),
                NativeInput::Inline {
                    mime: "image/png".into(),
                    bytes: vec![0x89, 0x50, 0x4E, 0x47],
                },
                NativeInput::Text("再回答".into()),
            ],
            Some(512),
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        let parts = &value["contents"][0]["parts"];
        assert_eq!(parts[0]["text"], "先看这个");
        assert_eq!(parts[1]["inlineData"]["mimeType"], "image/png");
        assert_eq!(parts[2]["text"], "再回答");
        assert_eq!(value["generationConfig"]["maxOutputTokens"], 512);
    }

    #[test]
    fn text_only_route_rejects_inline_media_without_downgrade() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let error = build_request(
            &endpoint,
            None,
            &[NativeInput::Inline {
                mime: "image/png".into(),
                bytes: vec![1],
            }],
            None,
        )
        .unwrap_err();
        assert!(error.contains("不支持内嵌媒体"), "{error}");
    }

    #[test]
    fn parse_generate_response_keeps_supplier_order() {
        let body = r#"{
            "candidates": [{
                "content": {"role": "model", "parts": [
                    {"text": "第一段文本"},
                    {"inlineData": {"mimeType": "image/png", "data": "AAE="}},
                    {"text": "第二段文本"},
                    {"fileData": {"fileUri": "https://example.test/f.txt"}}
                ]}
            }]
        }"#;
        let parts = parse_generate_response(body).unwrap();
        assert_eq!(parts.len(), 4);
        assert!(matches!(&parts[0], NativePart::Text(t) if t == "第一段文本"));
        assert!(
            matches!(&parts[1], NativePart::InlineMedia { mime, bytes } if mime == "image/png" && bytes == &[0, 1])
        );
        assert!(matches!(&parts[2], NativePart::Text(t) if t == "第二段文本"));
        assert!(matches!(&parts[3], NativePart::FileRef { name } if name.ends_with("f.txt")));
    }

    #[test]
    fn parse_generate_response_rejects_empty_results() {
        assert!(parse_generate_response(r#"{"candidates":[{"content":{"parts":[]}}]}"#).is_err());
        assert!(parse_generate_response(r#"{}"#).is_err());
    }

    #[test]
    fn search_declaration_and_grounding_are_native_and_summarized() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request_with(
            &endpoint,
            None,
            &[NativeInput::Text("今天有什么新进展".into())],
            None,
            &NativeRequestConfig {
                search: true,
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["tools"][0], json!({"googleSearch": {}}));

        // A grounded answer carries the queries and sources the supplier ran.
        let response = parse_generate_response_full(
            r#"{
            "candidates": [{
                "content": {"parts": [{"text": "基于搜索的回答"}]},
                "groundingMetadata": {
                    "webSearchQueries": ["hino 最新版本"],
                    "groundingChunks": [
                        {"web": {"uri": "https://example.test/a", "title": "官方文档"}}
                    ]
                }
            }],
            "usageMetadata": {"promptTokenCount": 12, "candidatesTokenCount": 7}
        }"#,
        )
        .unwrap();
        assert_eq!(response.grounding.search_queries, vec!["hino 最新版本"]);
        assert_eq!(response.grounding.sources.len(), 1);
        assert!(response.grounding.sources[0].contains("example.test"));
        assert_eq!(response.usage, Some((12, 7)));
        assert!(matches!(&response.parts[0], NativePart::Text(t) if t == "基于搜索的回答"));
    }

    #[test]
    fn search_off_means_no_search_tool_and_no_grounding() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request_with(
            &endpoint,
            None,
            &[NativeInput::Text("不需要联网".into())],
            None,
            &NativeRequestConfig::default(),
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert!(value.get("tools").is_none(), "search must not be declared");
        let response = parse_generate_response_full(
            r#"{"candidates":[{"content":{"parts":[{"text":"本地回答"}]}}]}"#,
        )
        .unwrap();
        assert!(response.grounding.search_queries.is_empty());
        assert!(response.grounding.sources.is_empty());
    }

    #[test]
    fn structured_output_accepts_valid_json_and_labels_each_failure() {
        let schema = json!({
            "type": "object",
            "properties": {"name": {"type": "string"}},
            "required": ["name"]
        });
        assert!(validate_structured(&schema, r#"{"name":"hino"}"#).is_ok());
        // Schema without a type is rejected as invalid up front.
        assert_eq!(
            validate_structured(&json!({"properties": {}}), r#"{"a":1}"#),
            Err(StructuredIssue::InvalidSchema)
        );
        // Plain text instead of JSON.
        assert_eq!(
            validate_structured(&schema, "今天天气不错"),
            Err(StructuredIssue::TextInstead)
        );
        // Truncated/incomplete JSON.
        assert_eq!(
            validate_structured(
                &schema,
                r#"{"name":"hino","extra":"…",
            "#
            ),
            Err(StructuredIssue::Partial)
        );
        // Valid JSON missing a required property.
        assert_eq!(
            validate_structured(&schema, r#"{"other":1}"#),
            Err(StructuredIssue::SchemaMismatch)
        );
    }

    #[test]
    fn structured_output_declares_response_schema_on_the_wire() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request_with(
            &endpoint,
            None,
            &[NativeInput::Text("给出结构化信息".into())],
            None,
            &NativeRequestConfig {
                response_schema: Some(
                    json!({"type":"object","properties":{"a":{"type":"string"}}}),
                ),
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            value["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert_eq!(
            value["generationConfig"]["responseJsonSchema"]["type"],
            "object"
        );
    }

    #[test]
    fn numeric_reasoning_budget_is_declared_as_a_number() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request_with(
            &endpoint,
            None,
            &[NativeInput::Text("深度推理题".into())],
            None,
            &NativeRequestConfig {
                reasoning: Some("1024".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            value["generationConfig"]["thinkingConfig"]["thinkingBudget"],
            1024
        );
    }
}
