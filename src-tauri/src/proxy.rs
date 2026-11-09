use crate::api::loopback;
use std::{
    collections::HashMap,
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree},
    Networking::WinHttp::*,
};

#[derive(Default, Clone)]
pub struct Settings {
    pub manual: Option<String>,
    pub bypass: String,
    pub pac: Option<String>,
    pub auto_detect: bool,
}
unsafe fn wide_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn system_settings() -> Result<Settings, String> {
    let mut c = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    unsafe {
        if WinHttpGetIEProxyConfigForCurrentUser(&mut c) == 0 {
            if GetLastError() == 2 {
                return Ok(Settings::default());
            }
            return Err("无法读取 Windows 系统代理配置。".into());
        }
        let raw = wide_string(c.lpszProxy);
        let pac = wide_string(c.lpszAutoConfigUrl);
        let settings = Settings {
            manual: (!raw.is_empty()).then_some(raw),
            bypass: wide_string(c.lpszProxyBypass),
            pac: (!pac.is_empty()).then_some(pac),
            auto_detect: c.fAutoDetect != 0,
        };
        for p in [c.lpszProxy, c.lpszProxyBypass, c.lpszAutoConfigUrl] {
            if !p.is_null() {
                GlobalFree(p.cast());
            }
        }
        Ok(settings)
    }
}
fn glob(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == b'?' || p[i].eq_ignore_ascii_case(&t[j])) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == b'*' {
            star = Some(i);
            i += 1;
            mark = j;
        } else if let Some(s) = star {
            mark += 1;
            j = mark;
            i = s + 1;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == b'*' {
        i += 1;
    }
    i == p.len()
}
fn bypasses(url: &url::Url, bypass: &str) -> bool {
    let host = url.host_str().unwrap_or("");
    let authority = format!("{}:{}", host, url.port_or_known_default().unwrap_or(0));
    bypass
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| {
            if p.eq_ignore_ascii_case("<local>") {
                !host.contains('.')
            } else if p.contains("://") {
                glob(p, url.as_str())
            } else {
                glob(p, host) || glob(p, &authority)
            }
        })
}
fn manual_route(url: &url::Url, manual: Option<&str>) -> Result<Option<String>, String> {
    let Some(manual) = manual else {
        return Ok(None);
    };
    let mut fallback = None;
    for entry in manual.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((scheme, proxy)) = entry.split_once('=') {
            if scheme.eq_ignore_ascii_case(url.scheme()) {
                return proxy_address(proxy).map(Some);
            }
        } else {
            fallback = Some(entry);
        }
    }
    fallback.map(proxy_address).transpose()
}
fn proxy_address(proxy: &str) -> Result<String, String> {
    let value = proxy.trim();
    let result = if value.contains("://") {
        value.into()
    } else {
        format!("http://{value}")
    };
    let u = url::Url::parse(&result).map_err(|_| "Windows 系统代理地址无效。")?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("该系统代理类型暂不支持，请使用 HTTP 代理。".into());
    }
    Ok(result)
}
pub async fn route_for_settings(
    url: &url::Url,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<Option<String>, String> {
    if loopback(url) || bypasses(url, &settings.bypass) {
        return Ok(None);
    }
    if settings.pac.is_some() || settings.auto_detect {
        match pac_route(url, settings, cancel).await {
            Ok(route) => return Ok(route),
            Err(PacError::Missing) if settings.pac.is_none() => {}
            Err(PacError::Missing) => return Err("找不到配置的自动代理脚本。".into()),
            Err(PacError::Other(e)) => return Err(e),
        }
    }
    manual_route(url, settings.manual.as_deref())
}
type CompletionMap = Mutex<HashMap<usize, oneshot::Sender<u32>>>;
static COMPLETIONS: OnceLock<CompletionMap> = OnceLock::new();
static NEXT: AtomicUsize = AtomicUsize::new(1);
fn completions() -> &'static CompletionMap {
    COMPLETIONS.get_or_init(|| Mutex::new(HashMap::new()))
}
unsafe extern "system" fn callback(
    _handle: *mut c_void,
    context: usize,
    status: u32,
    info: *mut c_void,
    len: u32,
) {
    let code = if status == WINHTTP_CALLBACK_STATUS_GETPROXYFORURL_COMPLETE {
        0
    } else if status == WINHTTP_CALLBACK_STATUS_REQUEST_ERROR
        && !info.is_null()
        && len as usize >= std::mem::size_of::<WINHTTP_ASYNC_RESULT>()
    {
        (*(info as *const WINHTTP_ASYNC_RESULT)).dwError
    } else {
        return;
    };
    if let Ok(mut map) = completions().lock() {
        if let Some(tx) = map.remove(&context) {
            let _ = tx.send(code);
        }
    }
}
struct Handles {
    session: usize,
    resolver: usize,
    id: usize,
}
impl Drop for Handles {
    fn drop(&mut self) {
        if let Ok(mut map) = completions().lock() {
            map.remove(&self.id);
        }
        unsafe {
            if self.resolver != 0 {
                WinHttpCloseHandle(self.resolver as *mut c_void);
            }
            if self.session != 0 {
                WinHttpCloseHandle(self.session as *mut c_void);
            }
        }
    }
}
enum PacError {
    Missing,
    Other(String),
}
async fn pac_route(
    url: &url::Url,
    settings: &Settings,
    cancel: &CancellationToken,
) -> Result<Option<String>, PacError> {
    let agent = wide("hino-ai-chat/0.2");
    let target = wide(url.as_str());
    let pac = wide(settings.pac.as_deref().unwrap_or(""));
    let mut handles = Handles {
        session: unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                null(),
                null(),
                WINHTTP_FLAG_ASYNC,
            )
        } as usize,
        resolver: 0,
        id: NEXT.fetch_add(1, Ordering::Relaxed),
    };
    if handles.session == 0 {
        return Err(PacError::Other("无法启动 Windows 自动代理解析。".into()));
    }
    unsafe {
        WinHttpSetStatusCallback(
            handles.session as *mut c_void,
            Some(callback),
            WINHTTP_CALLBACK_FLAG_REQUEST_ERROR | WINHTTP_CALLBACK_FLAG_GETPROXYFORURL_COMPLETE,
            0,
        );
    }
    let code = {
        let mut resolver = null_mut();
        let code =
            unsafe { WinHttpCreateProxyResolver(handles.session as *const c_void, &mut resolver) };
        handles.resolver = resolver as usize;
        code
    };
    if code != 0 {
        return Err(PacError::Other("Windows 自动代理解析器不可用。".into()));
    }
    let (tx, rx) = oneshot::channel();
    completions()
        .lock()
        .map_err(|_| PacError::Other("代理状态不可用。".into()))?
        .insert(handles.id, tx);
    let code = {
        let options = WINHTTP_AUTOPROXY_OPTIONS {
            dwFlags: if settings.pac.is_some() {
                WINHTTP_AUTOPROXY_CONFIG_URL
            } else {
                WINHTTP_AUTOPROXY_AUTO_DETECT
            },
            dwAutoDetectFlags: WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A,
            lpszAutoConfigUrl: if settings.pac.is_some() {
                pac.as_ptr()
            } else {
                null()
            },
            fAutoLogonIfChallenged: 0,
            ..Default::default()
        };
        unsafe {
            WinHttpGetProxyForUrlEx(
                handles.resolver as *const c_void,
                target.as_ptr(),
                &options,
                handles.id,
            )
        }
    };
    let result = if code == 997 {
        tokio::select! {biased;_=cancel.cancelled()=>return Err(PacError::Other("已停止生成。".into())),r=tokio::time::timeout(Duration::from_secs(12),rx)=>r.map_err(|_|PacError::Other("系统自动代理解析超时，请检查 Windows 代理设置。".into()))?.map_err(|_|PacError::Other("自动代理解析中断。".into()))?}
    } else {
        code
    };
    if result == 12180 {
        return Err(PacError::Missing);
    }
    if result != 0 {
        return Err(PacError::Other(format!(
            "自动代理解析失败（Windows {result}），请检查系统代理设置。"
        )));
    }
    let mut result = WINHTTP_PROXY_RESULT::default();
    let code = unsafe { WinHttpGetProxyResult(handles.resolver as *const c_void, &mut result) };
    if code != 0 {
        return Err(PacError::Other("无法取得自动代理结果。".into()));
    }
    let route = unsafe {
        if result.cEntries == 0 || result.pEntries.is_null() {
            Ok(None)
        } else {
            let first = &*result.pEntries;
            if first.fProxy == 0 || first.fBypass != 0 {
                Ok(None)
            } else {
                let host = wide_string(first.pwszProxy);
                let scheme = if first.ProxyScheme == WINHTTP_INTERNET_SCHEME_HTTPS {
                    "https"
                } else if first.ProxyScheme == WINHTTP_INTERNET_SCHEME_HTTP {
                    "http"
                } else {
                    ""
                };
                if scheme.is_empty() {
                    Err(PacError::Other("自动代理返回的类型暂不支持。".into()))
                } else {
                    Ok(Some(format!("{scheme}://{host}:{}", first.ProxyPort)))
                }
            }
        }
    };
    unsafe {
        WinHttpFreeProxyResult(&mut result);
    }
    route
}
static CLIENTS: OnceLock<Mutex<HashMap<Option<String>, reqwest::Client>>> = OnceLock::new();
pub async fn client_for_url(
    url: &str,
    cancel: &CancellationToken,
) -> Result<reqwest::Client, String> {
    let u = url::Url::parse(url).map_err(|_| "API 地址无效。")?;
    let route = if loopback(&u) {
        None
    } else {
        route_for_settings(&u, &system_settings()?, cancel).await?
    };
    let mut clients = CLIENTS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| "网络状态不可用。")?;
    if let Some(client) = clients.get(&route) {
        return Ok(client.clone());
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .tls_backend_native()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(180));
    if let Some(proxy) = &route {
        builder = builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| "系统代理地址无效。")?);
    }
    let client = builder.build().map_err(|_| "无法创建网络连接。")?;
    if clients.len() > 8 {
        clients.clear();
    }
    clients.insert(route, client.clone());
    Ok(client)
}
