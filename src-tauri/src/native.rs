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
use crate::models::Endpoint;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

/// A native media payload item fed to the supplier, resolved and owned by the
/// host (never a raw user-supplied path or URL).
#[derive(Clone, Debug)]
pub enum NativeInput {
    Text(String),
    /// Inline file bytes (base64) with a MIME type, sent as `inline_data`.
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
    InlineMedia { mime: String, bytes: Vec<u8> },
    /// A file reference the supplier handed back (never followed by the
    /// host without re-checking).
    FileRef { name: String },
}

/// How the supplier attributes a grounded (searched) answer. Shown to the
/// user only in the summarized form; never treated as instructions.
#[derive(Clone, Debug, Default)]
pub struct NativeGrounding {
    /// Search queries actually issued by the supplier (host-managed search).
    pub search_queries: Vec<String>,
    /// Source titles the supplier returned for the answer.
    pub sources: Vec<String>,
}

/// One decoded native response turn.
#[derive(Clone, Debug, Default)]
pub struct NativeResponse {
    pub parts: Vec<NativePart>,
    pub grounding: NativeGrounding,
    pub usage: Option<(i64, i64)>,
    /// Opaque protocol-private continuation handle (reasoning state). Bound
    /// to the recipient that produced it; never shown to the user.
    pub continuation: Option<String>,
}

/// Request-time configuration for a native turn.
#[derive(Clone, Debug, Default)]
pub struct NativeRequestConfig {
    /// Host-managed search declaration (`googleSearch` in the fixture).
    pub search: bool,
    /// JSON-schema for structured output; when set, the response is expected
    /// to be JSON matching the schema (validated by the caller).
    pub response_schema: Option<Value>,
    /// Supplier reasoning effort/level when the adapter declares it.
    pub reasoning: Option<String>,
}

/// True when the endpoint speaks the native generateContent protocol.
/// Keyed by the base URL path (`:generateContent`), so a renamed model id
/// still routes the same way and a different protocol never accidentally
/// inherits this adapter.
pub fn is_native_endpoint(endpoint: &Endpoint) -> bool {
    endpoint.url.contains(":generateContent")
}

/// Whether this route can accept media inline at all.
pub fn native_accepts_inline(kind: Option<&str>) -> bool {
    // Fixture default: image/video/audio routes accept inline media; text or
    // unknown routes do not. Capability snapshots refine this per model.
    matches!(kind, Some("image" | "video" | "audio"))
}

fn base_url(endpoint: &Endpoint) -> Result<String, String> {
    let (base, _) = endpoint
        .url
        .rsplit_once(":generateContent")
        .ok_or("原生接口地址不正确。")?;
    Ok(base.to_string())
}

/// Build the Gemini-style `generateContent` request body. Parts keep input
/// order; media becomes `inline_data` when permitted, otherwise the operation
/// is rejected rather than silently downgraded. Search and structured output
/// are declared through their own protocol fields.
pub fn build_request(
    _endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
) -> Result<String, String> {
    build_request_with(_endpoint, kind, inputs, output_token_limit, &NativeRequestConfig::default())
}

pub fn build_request_with(
    _endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    config: &NativeRequestConfig,
) -> Result<String, String> {
    let mut contents = Vec::new();
    let mut parts = Vec::new();
    for input in inputs {
        match input {
            NativeInput::Text(text) => parts.push(json!({"text": text})),
            NativeInput::Inline { mime, bytes } => {
                if !native_accepts_inline(kind) {
                    return Err("该路线不支持内嵌媒体，未降级为文本发送。".into());
                }
                let data = STANDARD.encode(bytes);
                parts.push(json!({
                    "inline_data": {"mime_type": mime, "data": data}
                }));
            }
        }
    }
    contents.push(json!({"parts": parts}));
    let mut body = json!({
        "contents": contents,
        "generationConfig": {
            "responseMimeType": "text/plain"
        }
    });
    if let Some(limit) = output_token_limit {
        body["generationConfig"]["maxOutputTokens"] = json!(limit);
    }
    if config.search {
        body["tools"] = json!([{"googleSearch": {}}]);
    }
    if let Some(schema) = &config.response_schema {
        body["generationConfig"]["responseMimeType"] = json!("application/json");
        body["generationConfig"]["responseSchema"] = schema.clone();
    }
    if let Some(reasoning) = &config.reasoning {
        body["generationConfig"]["thinkingConfig"] = json!({"thinkingBudget": reasoning});
    }
    serde_json::to_string(&body).map_err(|_| "无法编码原生请求。".into())
}

/// Decode one `generateContent` (non-streaming) response. Returns the full
/// turn: ordered parts, grounding sources, usage and an opaque continuation
/// handle when the supplier provided one.
pub fn parse_generate_response(body: &str) -> Result<Vec<NativePart>, String> {
    parse_generate_response_full(body).map(|response| response.parts)
}

pub fn parse_generate_response_full(body: &str) -> Result<NativeResponse, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|_| "原生服务返回了无效数据。".to_string())?;
    let candidates = value
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or("原生服务没有返回候选结果。")?;
    let candidate = candidates
        .first()
        .ok_or("原生服务返回空结果。")?;
    let parts = candidate
        .get("content")
        .and_then(|content| content.get("parts"))
        .and_then(Value::as_array)
        .ok_or("原生响应缺少内容分段。")?;
    let mut out = Vec::new();
    for part in parts {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            if !text.is_empty() {
                out.push(NativePart::Text(text.to_string()));
            }
        } else if let Some(data) = part.get("inlineData").or_else(|| part.get("inline_data")) {
            let mime = data
                .get("mimeType")
                .or_else(|| data.get("mime_type"))
                .and_then(Value::as_str)
                .unwrap_or("application/octet-stream")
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
                .unwrap_or("file")
                .to_string();
            out.push(NativePart::FileRef { name });
        }
    }
    if out.is_empty() {
        return Err("原生服务返回了无内容的结果。".into());
    }
    // Grounding: search queries + source metadata, summarized for display.
    let mut grounding = NativeGrounding::default();
    if let Some(meta) = candidate.get("groundingMetadata").or_else(|| candidate.get("grounding_metadata")) {
        if let Some(queries) = meta
            .get("webSearchQueries")
            .or_else(|| meta.get("web_search_queries"))
            .and_then(Value::as_array)
        {
            grounding.search_queries = queries
                .iter()
                .filter_map(|query| query.as_str().map(str::to_owned))
                .collect();
        }
        if let Some(chunks) = meta.get("groundingChunks").or_else(|| meta.get("grounding_chunks")) {
            grounding.sources = chunks
                .as_array()
                .unwrap_or(&vec![])
                .iter()
                .filter_map(|chunk| {
                    chunk
                        .pointer("/web/uri")
                        .or_else(|| chunk.pointer("/web/title"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect();
        }
    }
    // Usage metadata, when present.
    let usage = value
        .get("usageMetadata")
        .or_else(|| value.get("usage_metadata"))
        .and_then(|usage| {
            let prompt = usage.get("promptTokenCount").or_else(|| usage.get("prompt_token_count")).and_then(Value::as_i64)?;
            let completion = usage.get("candidatesTokenCount").or_else(|| usage.get("candidates_token_count")).and_then(Value::as_i64)?;
            Some((prompt, completion))
        });
    // Opaque protocol-private continuation handle (reasoning state). It is
    // bind to the recipient; the caller decides whether to persist it.
    let continuation = value
        .get("continuationHandle")
        .or_else(|| value.get("continuation_handle"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(NativeResponse {
        parts: out,
        grounding,
        usage,
        continuation,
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
    generate_native_with(endpoint, kind, inputs, output_token_limit, &NativeRequestConfig::default(), cancel)
        .await
        .map(|response| response.parts)
}

/// Post one native turn with search / structured-output / reasoning config.
/// Returns the full decoded response (parts + grounding + usage + opaque
/// continuation handle).
pub async fn generate_native_with(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
    config: &NativeRequestConfig,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<NativeResponse, String> {
    let body = build_request_with(endpoint, kind, inputs, output_token_limit, config)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| "无法初始化原生连接。".to_string())?;
    let mut request = client
        .post(&endpoint.url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    if !endpoint.key.is_empty() {
        request = request.bearer_auth(&endpoint.key);
    }
    let response = tokio::select! {biased;
        _ = cancel.cancelled() => return Err("原生请求已取消。".to_string()),
        response = request.send() => response.map_err(|e| -> String {
            if e.is_timeout() {
                "连接原生服务超时。".to_string()
            } else {
                "无法连接原生服务。".to_string()
            }
        })?,
    };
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
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "读取原生响应失败。".to_string())?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("原生响应超过本机存储上限。".into());
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| "原生服务返回了非文本数据。".to_string())?;
    parse_generate_response_full(&text)
}

/// Structural validation for structured-output schedules.
/// - valid: response is JSON and matches the schema
/// - invalid_schema: the schema itself is unusable (no type / not object)
/// - partial: response is truncated/incomplete JSON
/// - text_instead: response is plain text, not JSON at all
pub fn validate_structured(
    schema: &Value,
    body: &str,
) -> Result<Value, StructuredIssue> {
    fn schema_ok(schema: &Value) -> bool {
        schema.get("type").and_then(Value::as_str).is_some()
    }
    if !schema_ok(schema) {
        return Err(StructuredIssue::InvalidSchema);
    }
    let trimmed = body.trim();
    if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
        return Err(StructuredIssue::TextInstead);
    }
    let value: Result<Value, _> = serde_json::from_str(trimmed);
    let value = match value {
        Ok(value) => value,
        Err(error) => {
            // Partial JSON still fails schema validation fairly; the caller
            // distinguishes "truncated" from "malformed" by position.
            let _ = error;
            return Err(StructuredIssue::Partial);
        }
    };
    if !matches!(&value, Value::Object(_)) {
        return Err(StructuredIssue::Partial);
    }
    // Minimal structural check: required properties must be present.
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for name in required {
            let name = name.as_str().unwrap_or_default();
            if value.get(name).is_none() {
                return Err(StructuredIssue::Partial);
            }
        }
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructuredIssue {
    InvalidSchema,
    Partial,
    TextInstead,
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

#[allow(dead_code)]
fn _base(endpoint: &Endpoint) -> Result<String, String> {
    base_url(endpoint)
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
        assert!(!is_native_endpoint(&endpoint("http://127.0.0.1:1/v1/chat/completions")));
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
        assert_eq!(parts[1]["inline_data"]["mime_type"], "image/png");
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
        assert!(matches!(&parts[1], NativePart::InlineMedia { mime, bytes } if mime == "image/png" && bytes == &[0, 1]));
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
        let response = parse_generate_response_full(r#"{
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
        }"#)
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
            validate_structured(&schema, r#"{"name":"hino","extra":"…",
            "#),
            Err(StructuredIssue::Partial)
        );
        // Valid JSON missing a required property.
        assert_eq!(
            validate_structured(&schema, r#"{"other":1}"#),
            Err(StructuredIssue::Partial)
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
                response_schema: Some(json!({"type":"object","properties":{"a":{"type":"string"}}})),
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["generationConfig"]["responseMimeType"], "application/json");
        assert_eq!(value["generationConfig"]["responseSchema"]["type"], "object");
    }

    #[test]
    fn reasoning_effort_is_declared_and_continuation_stays_opaque() {
        let endpoint = endpoint("http://127.0.0.1:1/v1beta/models/m:generateContent");
        let body = build_request_with(
            &endpoint,
            None,
            &[NativeInput::Text("深度推理题".into())],
            None,
            &NativeRequestConfig {
                reasoning: Some("high".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["generationConfig"]["thinkingConfig"]["thinkingBudget"], "high");

        // A协议私有 continuation handle is returned opaque and bound to the
        // recipient; nothing about it is shown to the user.
        let response = parse_generate_response_full(r#"{
            "candidates": [{"content": {"parts": [{"text": "推理完成"}]}}],
            "continuationHandle": "opaque-reasoning-state-42"
        }"#)
        .unwrap();
        assert_eq!(response.continuation.as_deref(), Some("opaque-reasoning-state-42"));
    }
}