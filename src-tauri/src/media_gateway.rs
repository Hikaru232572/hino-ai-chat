//! Redirect-free Magpie media transport. The host supplies a frozen route and
//! guards every poll of the HTTP future against changes in local authorization.
use crate::model_operations::OPERATION_BODY_LIMIT;
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, multipart::{Form, Part}, Response, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

const MEDIA_TIMEOUT: Duration = Duration::from_secs(120);
const VIDEO_POLL_TIMEOUT: Duration = Duration::from_secs(20);
const METADATA_LIMIT: u64 = 128 * 1024;
const IMAGE_RESPONSE_LIMIT: u64 = OPERATION_BODY_LIMIT / 3 * 4 + METADATA_LIMIT;

pub(crate) struct MediaEndpoint {
    base: Url,
    key: String,
    client: reqwest::Client,
}

pub(crate) struct MediaInput {
    pub(crate) media_type: String,
    pub(crate) bytes: Vec<u8>,
}

pub(crate) struct MediaOutput {
    pub(crate) format: MediaFormat,
    pub(crate) bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaFormat {
    Png,
    Jpeg,
    Webp,
    Mp4,
}

impl MediaFormat {
    pub(crate) fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
            Some(Self::Png)
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some(Self::Jpeg)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else if bytes.len() >= 16 && bytes.get(4..8) == Some(b"ftyp") {
            let size = u32::from_be_bytes(bytes[..4].try_into().ok()?) as usize;
            (16..=bytes.len()).contains(&size).then_some(Self::Mp4)
        } else {
            None
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Mp4 => "mp4",
        }
    }

    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Mp4 => "video/mp4",
        }
    }
}

impl MediaOutput {
    pub(crate) fn validated(
        bytes: Vec<u8>,
        video: bool,
        declared_type: Option<&str>,
    ) -> Result<Self, String> {
        let format = MediaFormat::sniff(&bytes).ok_or("媒体产物格式无法识别。")?;
        if (format == MediaFormat::Mp4) != video {
            return Err("媒体产物类型与计划操作不符。".into());
        }
        if let Some(declared) = declared_type {
            let declared = declared.split(';').next().unwrap_or("").trim();
            if !declared.eq_ignore_ascii_case(format.content_type())
                && !declared.eq_ignore_ascii_case("application/octet-stream")
            {
                return Err("媒体产物的声明类型与实际内容不符。".into());
            }
        }
        Ok(Self { format, bytes })
    }
}

pub(crate) struct SubmissionError {
    pub(crate) message: String,
    pub(crate) unknown: bool,
}

impl SubmissionError {
    fn unknown(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unknown: true,
        }
    }

    fn from_status(status: StatusCode) -> Self {
        Self {
            message: http_error(status),
            unknown: !matches!(status.as_u16(), 400 | 401 | 403 | 404 | 413 | 422 | 429),
        }
    }
}

impl MediaEndpoint {
    pub(crate) fn new(base_url: &str, key: String) -> Result<Self, String> {
        let base = Url::parse(base_url).map_err(|_| "媒体网关地址无效。")?;
        if !matches!(base.scheme(), "http" | "https")
            || base.host().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err("媒体网关地址无效。".into());
        }
        let client = reqwest::Client::builder()
            .user_agent(crate::magpie::USER_AGENT)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(MEDIA_TIMEOUT)
            .build()
            .map_err(|_| "无法初始化媒体连接。".to_string())?;
        Ok(Self { base, key, client })
    }

    fn route(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("HTTP(S) URL has a path")
            .pop_if_empty()
            .extend(segments.iter().copied());
        url
    }

    fn result_url(&self, reference: &str) -> Result<Url, String> {
        if reference.is_empty() {
            return Err("媒体服务未返回下载地址。".into());
        }
        let mut base = self.base.clone();
        base.path_segments_mut()
            .expect("HTTP(S) URL has a path")
            .push("");
        let target = base.join(reference).map_err(|_| "媒体下载地址无效。")?;
        if target.origin() != self.base.origin()
            || !target.username().is_empty()
            || target.password().is_some()
            || target.fragment().is_some()
        {
            return Err("媒体下载地址不在批准的网关来源。".into());
        }
        Ok(target)
    }

    pub(crate) async fn submit_image(
        &self,
        model: &str,
        prompt: &str,
        input: Option<MediaInput>,
    ) -> Result<ImageResponse, SubmissionError> {
        let request = match input {
            Some(image) => multipart(
                self.client.post(self.route(&["v1", "images", "edits"])),
                &[
                    ("model", model),
                    ("prompt", prompt),
                    ("n", "1"),
                    ("response_format", "b64_json"),
                ],
                "image",
                image,
            )?,
            None => self
                .client
                .post(self.route(&["v1", "images", "generations"]))
                .json(&json!({"model": model, "prompt": prompt, "n": 1, "response_format": "b64_json"})),
        };
        let body = self.submit(request, IMAGE_RESPONSE_LIMIT).await?;
        let data = body["data"]
            .as_array()
            .and_then(|items| items.first())
            .ok_or_else(|| SubmissionError::unknown("媒体服务没有返回图片结果。"))?;
        if let Some(inline) = data["b64_json"].as_str() {
            let bytes = STANDARD
                .decode(inline)
                .map_err(|_| SubmissionError::unknown("媒体返回的图片数据无效。"))?;
            if bytes.len() as u64 > OPERATION_BODY_LIMIT {
                return Err(SubmissionError::unknown("媒体内容超过本机存储上限。"));
            }
            return MediaOutput::validated(bytes, false, data["mime_type"].as_str())
                .map(ImageResponse::Inline)
                .map_err(SubmissionError::unknown);
        }
        let url = data["url"]
            .as_str()
            .ok_or_else(|| SubmissionError::unknown("媒体服务没有返回可下载图片。"))?;
        self.result_url(url)
            .map(ImageResponse::Url)
            .map_err(SubmissionError::unknown)
    }

    pub(crate) async fn submit_video(
        &self,
        model: &str,
        prompt: &str,
        input: Option<MediaInput>,
    ) -> Result<String, SubmissionError> {
        let request = self.client.post(self.route(&["v1", "videos"]));
        let request = match input {
            Some(image) => multipart(
                request,
                &[("model", model), ("prompt", prompt)],
                "input_reference",
                image,
            )?,
            None => request.json(&json!({"model": model, "prompt": prompt})),
        };
        let body = self.submit(request, METADATA_LIMIT).await?;
        let task_id = body["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256 && !matches!(*id, "." | ".."))
            .filter(|id| id.chars().all(|ch| !ch.is_control()))
            .ok_or_else(|| SubmissionError::unknown("视频服务没有返回有效任务 ID。"))?;
        Ok(task_id.to_string())
    }

    async fn submit(
        &self,
        request: reqwest::RequestBuilder,
        limit: u64,
    ) -> Result<Value, SubmissionError> {
        let response = request
            .header("x-api-key", &self.key)
            .send()
            .await
            .map_err(|error| SubmissionError::unknown(network_error(error)))?;
        if !response.status().is_success() {
            return Err(SubmissionError::from_status(response.status()));
        }
        let bytes = bounded_body(response, limit)
            .await
            .map_err(SubmissionError::unknown)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| SubmissionError::unknown("媒体服务返回了无效数据。"))
    }

    pub(crate) async fn poll_video(&self, task_id: &str) -> Result<VideoProgress, String> {
        let response = self
            .client
            .get(self.route(&["v1", "videos", task_id]))
            .header("x-api-key", &self.key)
            .timeout(VIDEO_POLL_TIMEOUT)
            .send()
            .await
            .map_err(network_error)?;
        if response.status() == StatusCode::GONE {
            return Ok(VideoProgress::Expired);
        }
        if !response.status().is_success() {
            return Err(http_error(response.status()));
        }
        let bytes = bounded_body(response, METADATA_LIMIT).await?;
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| "视频服务返回了无效数据。".to_string())?;
        match body["status"].as_str() {
            Some("succeeded" | "completed" | "ready" | "done") => {
                let url = body["output"].as_str().or_else(|| body["url"].as_str());
                let result = match url {
                    Some(reference) => self.result_url(reference),
                    None => Ok(self.route(&["v1", "videos", task_id, "content"])),
                };
                Ok(VideoProgress::Ready(result))
            }
            Some("failed" | "error") => Ok(VideoProgress::Failed),
            Some("cancelled" | "canceled") => Ok(VideoProgress::Cancelled),
            Some("expired") => Ok(VideoProgress::Expired),
            Some("queued" | "pending") => Ok(VideoProgress::Queued),
            Some("running" | "processing" | "in_progress") => Ok(VideoProgress::Running),
            _ => Err("视频服务返回了未知任务状态。".into()),
        }
    }

    pub(crate) async fn download(&self, url: Url, video: bool) -> Result<MediaOutput, String> {
        let url = self.result_url(url.as_str())?;
        let response = self
            .client
            .get(url)
            .header("x-api-key", &self.key)
            .send()
            .await
            .map_err(network_error)?;
        if !response.status().is_success() {
            return Err(http_error(response.status()));
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .map(|value| value.to_str().unwrap_or("").to_string());
        let bytes = bounded_body(response, OPERATION_BODY_LIMIT).await?;
        MediaOutput::validated(bytes, video, content_type.as_deref())
    }
}

/// Use fixed part names and filenames without putting user text in part headers.
fn multipart(
    request: reqwest::RequestBuilder,
    fields: &[(&str, &str)],
    file_part: &str,
    input: MediaInput,
) -> Result<reqwest::RequestBuilder, SubmissionError> {
    let extension = match input.media_type.as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => "png",
    };
    let part = Part::bytes(input.bytes)
        .file_name(format!("input.{extension}"))
        .mime_str(&input.media_type)
        .map_err(|_| SubmissionError { message: "图片附件的媒体格式无效。".into(), unknown: false })?;
    let form = fields.iter().fold(Form::new(), |form, (field, value)| {
        form.text((*field).to_string(), (*value).to_string())
    });
    Ok(request.multipart(form.part(file_part.to_string(), part)))
}

async fn bounded_body(mut response: Response, limit: u64) -> Result<Vec<u8>, String> {
    let oversized = "媒体内容超过本机存储上限。";
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        return Err(oversized.into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() as u64 > limit - bytes.len() as u64 {
            return Err(oversized.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(crate) enum ImageResponse {
    Inline(MediaOutput),
    Url(Url),
}

pub(crate) enum VideoProgress {
    Queued,
    Running,
    Ready(Result<Url, String>),
    Failed,
    Cancelled,
    Expired,
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "连接媒体服务超时。".into()
    } else {
        "无法完成媒体网络请求。".into()
    }
}

fn http_error(status: StatusCode) -> String {
    match status.as_u16() {
        300..=399 => "媒体请求返回重定向，已拒绝。",
        401 | 403 => "媒体接口鉴权失败，请检查网关密钥与模型权限。",
        404 => "媒体接口或模型不存在。",
        429 => "媒体接口请求频率受限或额度不足。",
        400 | 413 | 422 => "媒体请求被拒绝，请检查提示词或输入素材。",
        500..=599 => "媒体服务暂时不可用。",
        _ => "媒体接口请求失败。",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_addresses_must_resolve_to_the_original_origin() {
        let endpoint = MediaEndpoint::new("http://127.0.0.1:3425/proxy", "fixture".into()).unwrap();
        assert_eq!(
            endpoint.result_url("relative/file").unwrap().path(),
            "/proxy/relative/file"
        );
        assert_eq!(
            endpoint.result_url("/same-origin/path").unwrap().path(),
            "/same-origin/path"
        );
        for address in [
            "http://127.0.0.1:3426/elsewhere",
            "https://127.0.0.1:3425/elsewhere",
            "file:///tmp/result",
        ] {
            assert!(endpoint.result_url(address).is_err());
        }
    }

    #[tokio::test]
    async fn streamed_body_stops_at_the_byte_limit_without_content_length() {
        use axum::{
            body::{Body, Bytes},
            routing::get,
            Router,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/",
            get(|| async {
                let chunks = [
                    Ok::<_, std::io::Error>(Bytes::from_static(b"abc")),
                    Ok(Bytes::from_static(b"def")),
                ];
                Body::from_stream(futures_util::stream::iter(chunks))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .get(format!("http://{address}/"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.content_length(), None);
        assert!(bounded_body(response, 5)
            .await
            .unwrap_err()
            .contains("超过"));
    }
}
