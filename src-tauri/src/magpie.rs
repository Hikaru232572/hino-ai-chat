use serde::{Deserialize, Serialize};
use std::{net::IpAddr, path::PathBuf, time::Duration};
use url::Url;

pub const CLIENT_KEY: &str = "magpie-hino";
pub const USER_AGENT: &str = concat!("Hino/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionState {
    Unchecked,
    Offline,
    WrongService,
    Unauthorized,
    Unavailable,
    Connected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagpieModel {
    pub id: String,
    pub name: String,
    pub provider: Option<String>,
    pub routing_group: bool,
    pub reasoning: Option<bool>,
    pub supported_efforts: Vec<String>,
    pub available_efforts: Vec<String>,
    pub input_modalities: Vec<String>,
    pub output_modalities: Vec<String>,
    pub context_window: Option<usize>,
    pub max_output_tokens: Option<usize>,
    pub tool_call: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayRefresh {
    pub state: ConnectionState,
    pub url: Option<String>,
    pub version: Option<String>,
    pub error: Option<String>,
    pub models: Option<Vec<MagpieModel>>,
}

/// Normalize a gateway root, preserving any reverse-proxy path prefix.
pub fn normalize_address(address: &str) -> Result<String, String> {
    let address = address.trim();
    if address.is_empty() {
        return Err("请填写 Magpie 网关地址。".into());
    }
    let input = if address.contains("://") {
        address.to_owned()
    } else {
        format!("http://{address}")
    };
    let authority = input
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""));
    let mut url = Url::parse(&input).map_err(|_| "Magpie 网关地址格式无效。".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || authority.is_some_and(|s| s.contains('@'))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("请输入 HTTP(S) 网关地址，地址中不能包含密钥、查询参数或片段。".into());
    }
    let path = url.path().trim_end_matches('/');
    let root = path.strip_suffix("/v1").unwrap_or(path).to_string();
    url.set_path(&root);
    Ok(url.as_str().trim_end_matches('/').to_string())
}

pub fn is_loopback(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        None => false,
    }
}

fn request_key<'a>(url: &str, gateway_key: Option<&'a str>) -> Option<&'a str> {
    gateway_key
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != CLIENT_KEY)
        .or_else(|| is_loopback(url).then_some(CLIENT_KEY))
}

fn discovered_address() -> String {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os(home)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .map(|path| path.join(".config"))
        });
    let port = config
        .and_then(|p| std::fs::read(p.join("magpie").join("settings.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|v| v.get("port").and_then(|p| p.as_u64()))
        .filter(|p| (1024..=65535).contains(p))
        .unwrap_or(3425);
    format!("http://127.0.0.1:{port}")
}

#[derive(Deserialize)]
struct Hello {
    name: String,
    version: Option<String>,
}
#[derive(Deserialize)]
struct Catalog {
    data: Vec<CatalogModel>,
}
#[derive(Default, Deserialize)]
struct Modalities {
    #[serde(default)]
    input: Vec<String>,
    #[serde(default)]
    output: Vec<String>,
}
#[derive(Deserialize)]
struct Level {
    effort: String,
}
#[derive(Deserialize)]
struct CatalogModel {
    id: String,
    display_name: Option<String>,
    owned_by: Option<String>,
    reasoning: Option<bool>,
    #[serde(default)]
    reasoning_levels: Vec<String>,
    #[serde(default)]
    supported_reasoning_levels: Vec<Level>,
    #[serde(default)]
    modalities: Modalities,
    context_window: Option<usize>,
    max_output_tokens: Option<usize>,
    tool_call: Option<bool>,
}
impl From<CatalogModel> for MagpieModel {
    fn from(m: CatalogModel) -> Self {
        let mut supported_efforts = m.reasoning_levels;
        for level in m.supported_reasoning_levels {
            if !supported_efforts.contains(&level.effort) {
                supported_efforts.push(level.effort);
            }
        }
        let available_efforts = supported_efforts
            .iter()
            .filter(|s| matches!(s.as_str(), "low" | "medium" | "high" | "xhigh" | "max"))
            .cloned()
            .collect();
        let routing_group = m.id.starts_with("group/") || m.id.starts_with("auto/");
        Self {
            name: m
                .display_name
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| m.id.clone()),
            id: m.id,
            provider: m.owned_by,
            routing_group,
            reasoning: m.reasoning,
            supported_efforts,
            available_efforts,
            input_modalities: m.modalities.input,
            output_modalities: m.modalities.output,
            context_window: m.context_window,
            max_output_tokens: m.max_output_tokens,
            tool_call: m.tool_call,
        }
    }
}

pub async fn refresh(manual_url: Option<&str>, gateway_key: Option<&str>) -> GatewayRefresh {
    let address = manual_url
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(discovered_address);
    let url = match normalize_address(&address) {
        Ok(url) => url,
        Err(error) => {
            return GatewayRefresh {
                state: ConnectionState::Unavailable,
                url: None,
                version: None,
                error: Some(error),
                models: None,
            }
        }
    };
    let mut result = GatewayRefresh {
        state: ConnectionState::Unavailable,
        url: Some(url.clone()),
        version: None,
        error: None,
        models: None,
    };
    let client = match reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            result.error = Some("无法初始化 Magpie 网关连接。".into());
            return result;
        }
    };
    let Some(key) = request_key(&url, gateway_key) else {
        result.state = ConnectionState::Unauthorized;
        result.error = Some("此地址需要 Magpie 网关密钥。".into());
        return result;
    };
    let hello = match client
        .get(format!("{url}/api/hello"))
        .header("x-api-key", key)
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            result.state = if error.is_connect() {
                ConnectionState::Offline
            } else {
                ConnectionState::Unavailable
            };
            result.error = Some(
                if error.is_timeout() {
                    "连接 Magpie 网关超时。"
                } else {
                    "无法连接 Magpie 网关，请确认它正在运行。"
                }
                .into(),
            );
            return result;
        }
    };
    if hello.status() == reqwest::StatusCode::UNAUTHORIZED
        || hello.status() == reqwest::StatusCode::FORBIDDEN
    {
        result.state = ConnectionState::Unauthorized;
        result.error = Some("Magpie 网关拒绝访问，请检查密钥与网络共享设置。".into());
        return result;
    }
    if !hello.status().is_success() {
        result.state = if hello.status().is_server_error() {
            ConnectionState::Unavailable
        } else {
            ConnectionState::WrongService
        };
        result.error = Some("无法确认该地址是 Magpie 网关。".into());
        return result;
    }
    let hello = match hello.json::<Hello>().await {
        Ok(hello) if hello.name == "magpie" => hello,
        _ => {
            result.state = ConnectionState::WrongService;
            result.error = Some("该地址并非 Magpie 网关。".into());
            return result;
        }
    };
    result.version = hello.version;
    let response = match client
        .get(format!("{url}/v1/models?kind=chat"))
        .header("x-api-key", key)
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            result.error = Some(
                if error.is_timeout() {
                    "获取 Magpie 模型目录超时。"
                } else {
                    "无法读取 Magpie 模型目录。"
                }
                .into(),
            );
            return result;
        }
    };
    if response.status() == reqwest::StatusCode::UNAUTHORIZED
        || response.status() == reqwest::StatusCode::FORBIDDEN
    {
        result.state = ConnectionState::Unauthorized;
        result.error = Some("Magpie 网关密钥缺失或无效。".into());
        return result;
    }
    if !response.status().is_success() {
        result.error = Some("Magpie 模型目录暂时不可用。".into());
        return result;
    }
    match response.json::<Catalog>().await {
        Ok(catalog) => {
            let mut seen = std::collections::HashSet::new();
            if catalog.data.iter().any(|model| {
                model.id.trim().is_empty()
                    || model.id.chars().any(char::is_control)
                    || !seen.insert(&model.id)
            }) {
                result.error = Some("Magpie 模型目录包含无效或重复的模型 ID。".into());
            } else {
                result.state = ConnectionState::Connected;
                result.models = Some(catalog.data.into_iter().map(Into::into).collect());
            }
        }
        Err(_) => result.error = Some("Magpie 返回了无效的模型目录。".into()),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::get,
        Json, Router,
    };
    use serde_json::json;

    async fn serve(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{address}")
    }

    #[test]
    fn normalizes_and_rejects_unsafe_addresses() {
        assert_eq!(
            normalize_address("127.0.0.1:3425/v1/").unwrap(),
            "http://127.0.0.1:3425"
        );
        assert_eq!(
            normalize_address("https://example.com/proxy/v1").unwrap(),
            "https://example.com/proxy"
        );
        assert!(normalize_address("https://user:secret@example.com").is_err());
        assert!(normalize_address("https://@example.com").is_err());
        assert!(normalize_address("http://example.com/?key=secret").is_err());
        assert!(normalize_address("file:///secret").is_err());
        assert!(is_loopback("http://127.0.0.1:3425"));
        assert!(is_loopback("http://[::1]:3425"));
        assert!(!is_loopback("http://localhost.example.com"));
    }

    #[test]
    fn remote_requests_never_use_local_identity_as_a_gateway_key() {
        assert_eq!(request_key("http://192.168.1.10:3425", None), None);
        assert_eq!(
            request_key("http://192.168.1.10:3425", Some("magpie-hino")),
            None
        );
        assert_eq!(
            request_key("http://192.168.1.10:3425", Some(" secret ")),
            Some("secret")
        );
        assert_eq!(
            request_key("http://127.0.0.1:3425", None),
            Some("magpie-hino")
        );
    }

    #[tokio::test]
    async fn reads_catalog_with_identity_and_preserves_capabilities() {
        let router = Router::new()
            .route(
                "/api/hello",
                get(|| async { Json(json!({"name":"magpie", "version":"0.1.4851"})) }),
            )
            .route(
                "/v1/models",
                get(|headers: HeaderMap, uri: axum::http::Uri| async move {
                    if headers.get("x-api-key").and_then(|h| h.to_str().ok()) != Some("magpie-hino")
                        || headers.get("user-agent").and_then(|h| h.to_str().ok())
                            != Some(concat!("Hino/", env!("CARGO_PKG_VERSION")))
                        || uri.query() != Some("kind=chat")
                    {
                        return (StatusCode::BAD_REQUEST, Json(json!({})));
                    }
                    (
                        StatusCode::OK,
                        Json(json!({"object":"list", "data":[{
                            "id":"auto/Case-Sensitive", "display_name":"Route", "owned_by":"vendor",
                            "reasoning":true, "reasoning_levels":["none","low","xhigh"],
                            "supported_reasoning_levels":[{"effort":"none"},{"effort":"high"}],
                            "modalities":{"input":["text","image"],"output":["text"]},
                            "context_window":123456, "max_output_tokens":4096, "tool_call":true
                        }]})),
                    )
                }),
            );
        let address = serve(router).await;
        let result = refresh(Some(&address), None).await;
        assert_eq!(result.state, ConnectionState::Connected);
        assert_eq!(result.version.as_deref(), Some("0.1.4851"));
        let model = &result.models.unwrap()[0];
        assert_eq!(model.id, "auto/Case-Sensitive");
        assert!(model.routing_group);
        assert_eq!(model.provider.as_deref(), Some("vendor"));
        assert_eq!(model.supported_efforts, ["none", "low", "xhigh", "high"]);
        assert_eq!(model.available_efforts, ["low", "xhigh", "high"]);
        assert_eq!(model.input_modalities, ["text", "image"]);
        assert_eq!(model.context_window, Some(123456));
        assert_eq!(model.tool_call, Some(true));
    }

    #[tokio::test]
    async fn a_configured_key_authenticates_both_gateway_requests() {
        let handler = |headers: HeaderMap, uri: axum::http::Uri| async move {
            if headers.get("x-api-key").and_then(|h| h.to_str().ok()) != Some("sk-magpie-fixture") {
                return (StatusCode::UNAUTHORIZED, Json(json!({})));
            }
            let data = if uri.path() == "/api/hello" {
                json!({"name": "magpie"})
            } else {
                json!({"data": []})
            };
            (StatusCode::OK, Json(data))
        };
        let address = serve(
            Router::new()
                .route("/api/hello", get(handler))
                .route("/v1/models", get(handler)),
        )
        .await;
        let correct = refresh(Some(&address), Some("sk-magpie-fixture")).await;
        assert_eq!(correct.state, ConnectionState::Connected);
        assert!(correct.models.unwrap().is_empty());
        assert_eq!(
            refresh(Some(&address), None).await.state,
            ConnectionState::Unauthorized
        );
    }

    #[tokio::test]
    async fn wrong_service_and_rejected_keys_are_distinct() {
        let wrong = serve(Router::new().route(
            "/api/hello",
            get(|| async { Json(json!({"name":"another-service"})) }),
        ))
        .await;
        assert_eq!(
            refresh(Some(&wrong), None).await.state,
            ConnectionState::WrongService
        );
        let denied = serve(
            Router::new()
                .route(
                    "/api/hello",
                    get(|| async { Json(json!({"name":"magpie"})) }),
                )
                .route("/v1/models", get(|| async { StatusCode::UNAUTHORIZED })),
        )
        .await;
        assert_eq!(
            refresh(Some(&denied), None).await.state,
            ConnectionState::Unauthorized
        );
    }

    #[tokio::test]
    async fn empty_catalog_is_connected_and_redirects_are_not_followed() {
        let empty = serve(
            Router::new()
                .route(
                    "/api/hello",
                    get(|| async { Json(json!({"name":"magpie"})) }),
                )
                .route("/v1/models", get(|| async { Json(json!({"data":[]})) })),
        )
        .await;
        let result = refresh(Some(&empty), None).await;
        assert_eq!(result.state, ConnectionState::Connected);
        assert!(result.models.unwrap().is_empty());
        let redirect = serve(
            Router::new()
                .route(
                    "/api/hello",
                    get(|| async { (StatusCode::FOUND, [("location", "/real")]).into_response() }),
                )
                .route("/real", get(|| async { Json(json!({"name":"magpie"})) })),
        )
        .await;
        assert_ne!(
            refresh(Some(&redirect), None).await.state,
            ConnectionState::Connected
        );
    }
}
