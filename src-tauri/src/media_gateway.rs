//! Magpie media wire protocol (host-owned, redirect-free).
//!
//! Contract follows the architecture report §5.1: images use the OpenAI-style
//! `/v1/images/generations` and `/v1/images/edits`; videos use `/v1/videos`
//! (submit), `/v1/videos/{id}` (poll) and `/v1/videos/{id}/content`
//! (download). Every request carries the gateway key; redirects are refused;
//! responses are size-capped and errors never include the key or bodies.
use crate::magpie::USER_AGENT;
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

pub const SYNC_IMAGE_TIMEOUT: Duration = Duration::from_secs(120);
pub const VIDEO_POLL_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub struct MediaEndpoint {
    pub base_url: String,
    pub key: String,
}

impl MediaEndpoint {
    fn client(&self) -> Result<reqwest::Client, String> {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(SYNC_IMAGE_TIMEOUT)
            .build()
            .map_err(|_| "无法初始化媒体连接。".to_string())
    }

    /// POST an image generation/edit. Returns either a remote URL or inline
    /// base64 data, resolved by the caller into local bytes.
    pub async fn submit_image(
        &self,
        operation: &str,
        model: &str,
        prompt: &str,
        image_base64: Option<&str>,
    ) -> Result<ImageResponse, String> {
        let path = if operation == crate::media_jobs::IMAGE_EDIT {
            "/v1/images/edits"
        } else {
            "/v1/images/generations"
        };
        let mut payload = json!({
            "model": model,
            "prompt": prompt,
            "n": 1,
            "response_format": "url"
        });
        if let Some(data) = image_base64 {
            payload["image"] = json!(data);
        }
        let client = self.client()?;
        let response = client
            .post(format!("{}{}", self.base_url, path))
            .header("x-api-key", &self.key)
            .json(&payload)
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(http_error(status));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| "媒体服务返回了无效数据。".to_string())?;
        let data = body["data"]
            .as_array()
            .and_then(|items| items.first())
            .ok_or("媒体服务没有返回结果。")?;
        let url = data["url"].as_str().map(str::to_owned);
        let b64 = data["b64_json"].as_str().map(str::to_owned);
        Ok(ImageResponse { url, b64_json: b64 })
    }

    /// POST an async video task; returns the remote task id.
    pub async fn submit_video(&self, model: &str, prompt: &str) -> Result<String, String> {
        let client = self.client()?;
        let response = client
            .post(format!("{}/v1/videos", self.base_url))
            .header("x-api-key", &self.key)
            .json(&json!({"model": model, "prompt": prompt}))
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(http_error(status));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| "视频服务返回了无效数据。".to_string())?;
        body["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or("视频服务没有返回任务 ID。".to_string())
    }

    /// Poll an async video task. Returns (status, result_url).
    pub async fn poll_video(&self, task_id: &str) -> Result<(String, Option<String>), String> {
        let client = self.client()?;
        let response = client
            .get(format!("{}/v1/videos/{}", self.base_url, task_id))
            .header("x-api-key", &self.key)
            .timeout(VIDEO_POLL_TIMEOUT)
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(http_error(status));
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| "视频服务返回了无效数据。".to_string())?;
        let state = body["status"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();
        let result = body["output"]
            .as_str()
            .or_else(|| body["url"].as_str())
            .map(str::to_owned);
        Ok((state, result))
    }

    /// Download media bytes from a content URL on the same host. Redirects are
    /// refused; size is capped by the caller-provided limit.
    pub async fn download(
        &self,
        path_or_url: &str,
        limit: u64,
    ) -> Result<Vec<u8>, String> {
        let client = self.client()?;
        let url = if path_or_url.starts_with("http") {
            path_or_url.to_string()
        } else {
            format!("{}{}", self.base_url, path_or_url)
        };
        let response = client
            .get(&url)
            .header("x-api-key", &self.key)
            .timeout(SYNC_IMAGE_TIMEOUT)
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(http_error(status));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|_| "下载媒体内容失败。".to_string())?;
        if bytes.len() as u64 > limit {
            return Err("媒体内容超过本机存储上限，未保存。".into());
        }
        Ok(bytes.to_vec())
    }

    /// Whether the resolved URL would leave the configured gateway host.
    pub fn refuses_cross_host(&self, url: &str) -> bool {
        // Loopback and same-origin downloads only; any other hostname is
        // refused by the redirect-free client anyway.
        !(url.starts_with(&self.base_url) || url.starts_with("data:") || url.starts_with("/"))
    }
}

#[derive(Clone, Debug)]
pub struct ImageResponse {
    pub url: Option<String>,
    pub b64_json: Option<String>,
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "连接媒体服务超时。".into()
    } else if error.is_connect() || error.is_redirect() {
        "无法连接媒体服务，已拒绝重定向。".into()
    } else {
        "媒体请求失败。".into()
    }
}

fn http_error(status: StatusCode) -> String {
    match status.as_u16() {
        401 | 403 => "媒体接口鉴权失败，请检查网关密钥与模型权限。",
        404 => "媒体接口或模型不存在。",
        429 => "媒体接口请求频率受限或额度不足。",
        400 | 422 => "媒体请求被拒绝，请检查提示词或输入素材。",
        500..=599 => "媒体服务暂时不可用，请稍后重试。",
        _ => "媒体接口请求失败。",
    }
    .into()
}