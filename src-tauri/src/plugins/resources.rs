use crate::plugins::package::{portable_relative, valid_id, valid_version};
use crate::plugins::PluginHost;
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use std::collections::HashMap;
use std::io::{Read, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::http;
use tauri::Manager;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

pub const PACKAGE_SCHEME: &str = "hino-plugin";

pub fn handle_package_request(
    app: &tauri::AppHandle,
    request: http::Request<Vec<u8>>,
) -> http::Response<Vec<u8>> {
    let decoded = percent_decode_str(request.uri().path())
        .decode_utf8_lossy()
        .to_string();
    let trimmed = decoded.trim_start_matches('/');
    let mut parts = trimmed.splitn(3, '/');
    let id = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    let rest = parts.next().unwrap_or_default();
    if !valid_id(id) || !valid_version(version) || rest.is_empty() {
        return text_response(StatusCode::NOT_FOUND, "插件资源路径无效。");
    }
    let host = app.state::<PluginHost>();
    let root = host.store().version_dir(id, version);
    let candidate = root.join(rest);
    if !portable_relative(rest) {
        return text_response(StatusCode::NOT_FOUND, "插件资源路径无效。");
    }
    let Ok(canonical_root) = root.canonicalize() else {
        return text_response(StatusCode::NOT_FOUND, "插件版本不存在。");
    };
    let Ok(canonical) = candidate.canonicalize() else {
        return text_response(StatusCode::NOT_FOUND, "插件资源不存在。");
    };
    if !canonical.starts_with(&canonical_root) || !canonical.is_file() {
        return text_response(StatusCode::NOT_FOUND, "插件资源不存在。");
    }
    const MAX_RESOURCE: u64 = 16 * 1024 * 1024;
    let Ok(file) = std::fs::File::open(&canonical) else {
        return text_response(StatusCode::NOT_FOUND, "插件资源无法读取。");
    };
    let mut bytes = Vec::new();
    if file.take(MAX_RESOURCE + 1).read_to_end(&mut bytes).is_err() {
        return text_response(StatusCode::NOT_FOUND, "插件资源无法读取。");
    }
    if bytes.len() as u64 > MAX_RESOURCE {
        return text_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "请通过媒体服务读取大型资源。",
        );
    }
    let mut response = http::Response::new(bytes);
    *response.status_mut() = StatusCode::OK;
    let mime = mime_for(&canonical);
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, mime.parse().unwrap());
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        "cross-origin".parse().unwrap(),
    );
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

fn text_response(status: StatusCode, message: &str) -> http::Response<Vec<u8>> {
    let mut response = http::Response::new(message.as_bytes().to_vec());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        "text/plain; charset=utf-8".parse().unwrap(),
    );
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        "cross-origin".parse().unwrap(),
    );
    response
}

pub struct MediaServer {
    port: u16,
    tokens: Arc<Mutex<HashMap<String, String>>>,
}

struct MediaState {
    root: PathBuf,
    tokens: Arc<Mutex<HashMap<String, String>>>,
}

impl MediaServer {
    pub fn start(data_root: PathBuf) -> Option<Self> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        listener.set_nonblocking(true).ok()?;
        let tokens = Arc::new(Mutex::new(HashMap::new()));
        let state = Arc::new(MediaState {
            root: data_root,
            tokens: tokens.clone(),
        });
        let router = Router::new()
            .route("/media/{id}/{*path}", get(serve_media).options(preflight))
            .with_state(state);
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(_) => return,
                };
                let _ = axum::serve(listener, router).await;
            });
        });
        Some(Self { port, tokens })
    }

    pub fn url(&self, id: &str, relative: &str) -> Result<String, String> {
        if !valid_id(id) {
            return Err("插件 ID 无效。".into());
        }
        if !portable_relative(relative) {
            return Err("媒体路径必须是插件数据目录内的相对路径。".into());
        }
        let token = self
            .tokens
            .lock()
            .map_err(|_| "媒体令牌状态损坏。".to_string())?
            .entry(id.to_string())
            .or_insert_with(|| uuid::Uuid::new_v4().simple().to_string())
            .clone();
        let encoded = utf8_percent_encode(relative, NON_ALPHANUMERIC).to_string();
        Ok(format!(
            "http://127.0.0.1:{}/media/{}/{}?token={}",
            self.port, id, encoded, token
        ))
    }

    pub fn revoke(&self, id: &str) {
        self.tokens.lock().expect("media tokens").remove(id);
    }
}

async fn preflight() -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    add_cors(response.headers_mut());
    response
}

async fn serve_media(
    AxumState(state): AxumState<Arc<MediaState>>,
    AxumPath((id, path)): AxumPath<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if !valid_id(&id) || !portable_relative(&path) {
        return not_found("媒体路径无效。");
    }
    let expected = state
        .tokens
        .lock()
        .ok()
        .and_then(|tokens| tokens.get(&id).cloned());
    if expected
        .as_ref()
        .is_none_or(|token| query.get("token") != Some(token))
    {
        let mut response = not_found("媒体令牌无效。");
        *response.status_mut() = StatusCode::FORBIDDEN;
        return response;
    }
    let Ok(data_root) = tokio::fs::canonicalize(&state.root).await else {
        return not_found("插件数据目录不存在。");
    };
    let root = data_root.join(&id);
    let Ok(canonical_root) = tokio::fs::canonicalize(&root).await else {
        return not_found("插件数据目录不存在。");
    };
    if canonical_root != root {
        return not_found("插件数据目录越界。");
    }
    let Ok(canonical) = tokio::fs::canonicalize(root.join(&path)).await else {
        return not_found("媒体文件不存在。");
    };
    if !canonical.starts_with(&canonical_root) {
        return not_found("媒体文件不存在。");
    }
    let Ok(mut file) = tokio::fs::File::open(&canonical).await else {
        return not_found("媒体文件无法读取。");
    };
    let Ok(metadata) = file.metadata().await else {
        return not_found("媒体文件无法读取。");
    };
    if !metadata.is_file() {
        return not_found("媒体文件不存在。");
    }
    let total = metadata.len();
    let range_header = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let (start, length, partial) = match parse_range(range_header, total) {
        RangeSpec::Full => (0, total, false),
        RangeSpec::Partial(start, end) => (start, end - start + 1, true),
        RangeSpec::Unsatisfiable => {
            let mut response = not_found("请求范围无效。");
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                format!("bytes */{total}").parse().unwrap(),
            );
            add_cors(response.headers_mut());
            return response;
        }
    };
    if start != 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
        return not_found("媒体文件无法读取。");
    }
    let status = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let mut response = Response::new(axum::body::Body::from_stream(ReaderStream::new(
        file.take(length),
    )));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, mime_for(&canonical).parse().unwrap());
    headers.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    headers.insert(header::CONTENT_LENGTH, length.to_string().parse().unwrap());
    if status == StatusCode::PARTIAL_CONTENT {
        headers.insert(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{total}", start + length - 1)
                .parse()
                .unwrap(),
        );
    }
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    add_cors(headers);
    response
}

enum RangeSpec {
    Full,
    Partial(u64, u64),
    Unsatisfiable,
}

fn parse_range(value: Option<&str>, total: u64) -> RangeSpec {
    let Some(value) = value.map(str::trim) else {
        return RangeSpec::Full;
    };
    let Some(spec) = value.strip_prefix("bytes=") else {
        return RangeSpec::Full;
    };
    if total == 0 {
        return RangeSpec::Unsatisfiable;
    }
    let Some((start, end)) = spec.split_once('-') else {
        return RangeSpec::Full;
    };
    if start.is_empty() {
        let Ok(suffix) = end.parse::<u64>() else {
            return RangeSpec::Unsatisfiable;
        };
        if suffix == 0 {
            return RangeSpec::Unsatisfiable;
        }
        let start = total.saturating_sub(suffix);
        return RangeSpec::Partial(start, total - 1);
    }
    let Ok(start) = start.parse::<u64>() else {
        return RangeSpec::Unsatisfiable;
    };
    if start >= total {
        return RangeSpec::Unsatisfiable;
    }
    let end = if end.is_empty() {
        total - 1
    } else {
        match end.parse::<u64>() {
            Ok(end) => end.min(total - 1),
            Err(_) => return RangeSpec::Unsatisfiable,
        }
    };
    if end < start {
        return RangeSpec::Unsatisfiable;
    }
    RangeSpec::Partial(start, end)
}

fn add_cors(headers: &mut HeaderMap) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        "range".parse().unwrap(),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        "GET, OPTIONS".parse().unwrap(),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        "content-length, content-range, accept-ranges"
            .parse()
            .unwrap(),
    );
    headers.insert(
        header::HeaderName::from_static("cross-origin-resource-policy"),
        "cross-origin".parse().unwrap(),
    );
}

fn not_found(message: &str) -> Response {
    let mut response = (StatusCode::NOT_FOUND, message.to_string()).into_response();
    add_cors(response.headers_mut());
    response
}

fn mime_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}
