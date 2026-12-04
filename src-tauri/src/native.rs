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
/// is rejected rather than silently downgraded.
pub fn build_request(
    endpoint: &Endpoint,
    kind: Option<&str>,
    inputs: &[NativeInput],
    output_token_limit: Option<usize>,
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
    serde_json::to_string(&body).map_err(|_| "无法编码原生请求。".into())
}

/// Decode one `generateContent` (non-streaming) response into ordered parts.
pub fn parse_generate_response(body: &str) -> Result<Vec<NativePart>, String> {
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
    Ok(out)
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
    let body = build_request(endpoint, kind, inputs, output_token_limit)?;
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
    parse_generate_response(&text)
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
}