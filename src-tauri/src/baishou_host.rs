//! Local BaiShou service, with packaged release and development resources.
mod auto_write;
pub(crate) mod commands;
mod extraction;
pub(crate) mod pending_writes;
mod process;
mod provenance;
mod recall;
pub(crate) mod settings;

use process::Process;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    sync::{Mutex, RwLock},
    time::{timeout_at, Instant},
};

const MODEL_ID: &str = "local-multilingual-e5-small";
const DEFAULT_START_TIMEOUT_SECS: u64 = 60;
const SIDECAR: &str = "bot-vaults.json";
const RECALL_MAX_ENTRIES: usize = 3;
const RECALL_DEFAULT_CAP: usize = 2;

#[derive(Clone)]
pub struct Config {
    pub node: PathBuf,
    pub bundle: PathBuf,
    pub embed_server: PathBuf,
    pub rerank_model: Option<PathBuf>,
    pub data_root: PathBuf,
    pub embed_port: u16,
    pub startup_timeout: Duration,
    pub runtime_support: Option<PathBuf>,
}

impl Config {
    pub fn release(resource_dir: &Path, app_data: &Path) -> Result<Self, HostError> {
        // Tauri canonicalizes the executable path to \\?\ on Windows. Node's
        // CommonJS loader expects a regular drive path for its own scripts.
        let resource_dir = dunce::simplified(resource_dir);
        let resources = resource_dir.join("resources");
        let app_data = std::path::absolute(app_data).map_err(data_path_error)?;
        let runtime = resources.join("baishou/runtime");
        Ok(Self {
            node: resources.join("agent-sdk/node.exe"),
            bundle: runtime.join("dist/index.cjs"),
            embed_server: runtime.join("embed-server.cjs"),
            rerank_model: Self::rerank_model(Some(resource_dir.join("baishou-rerank"))),
            data_root: dunce::simplified(&app_data).join("baishou"),
            embed_port: 0,
            startup_timeout: Self::startup_timeout()?,
            runtime_support: Some(runtime.join("support")),
        })
    }

    fn rerank_model(default: Option<PathBuf>) -> Option<PathBuf> {
        match std::env::var_os("HINO_BAISHOU_RERANK_MODEL_DIR") {
            Some(path) if path == "off" => None,
            Some(path) if !path.is_empty() => Some(path.into()),
            _ => default.filter(|path| path.join("onnx/model_quantized.onnx").is_file()),
        }
    }

    fn startup_timeout() -> Result<Duration, HostError> {
        let seconds = match std::env::var("HINO_BAISHOU_START_TIMEOUT_SECS") {
            Ok(value) => value
                .parse::<u64>()
                .ok()
                .filter(|secs| (1..=3600).contains(secs))
                .ok_or_else(|| {
                    HostError::new(
                        "INVALID_START_TIMEOUT",
                        "HINO_BAISHOU_START_TIMEOUT_SECS 必须是 1 至 3600 秒。",
                    )
                })?,
            Err(_) => DEFAULT_START_TIMEOUT_SECS,
        };
        Ok(Duration::from_secs(seconds))
    }

    pub fn development(lane_data: &Path) -> Result<Self, HostError> {
        let env_path = |key: &str, default: &Path| {
            std::env::var_os(key)
                .filter(|value| !value.is_empty())
                .map_or_else(|| default.to_path_buf(), PathBuf::from)
        };
        let lane_data = std::path::absolute(lane_data).map_err(data_path_error)?;
        let data_root = lane_data.join(env_path("HINO_BAISHOU_DATA_DIR", Path::new("baishou")));
        if !data_root.strip_prefix(&lane_data).is_ok_and(|suffix| {
            !suffix.as_os_str().is_empty()
                && suffix
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
        }) {
            return Err(HostError::new(
                "INVALID_DATA_DIR",
                "HINO_BAISHOU_DATA_DIR 必须指向当前 Hino 数据目录内的独立子目录。",
            ));
        }
        let embed_port = match std::env::var("HINO_BAISHOU_EMBED_PORT") {
            Ok(port) => port.parse().map_err(|_| {
                HostError::new(
                    "INVALID_EMBED_PORT",
                    "HINO_BAISHOU_EMBED_PORT 必须是 0 至 65535。",
                )
            })?,
            Err(_) => 32100,
        };
        Ok(Self {
            node: env_path("HINO_BAISHOU_NODE", Path::new("node")),
            bundle: env_path(
                "HINO_BAISHOU_BUNDLE",
                Path::new(r"D:\baishou-memory-backend\runtime\dist\index.cjs"),
            ),
            embed_server: env_path(
                "HINO_BAISHOU_EMBED_SERVER",
                Path::new(r"D:\baishou-memory-backend\runtime\embed-server.cjs"),
            ),
            rerank_model: Self::rerank_model(None),
            data_root,
            embed_port,
            startup_timeout: Self::startup_timeout()?,
            runtime_support: Some(env_path(
                "HINO_BAISHOU_RUNTIME_SUPPORT",
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("baishou-runtime/support"),
            )),
        })
    }

    fn check_assets(&self) -> Result<(), HostError> {
        if !self.embed_server.is_file() {
            return Err(missing(
                "EMBED_SERVER_MISSING",
                "找不到本地嵌入服务",
                &self.embed_server,
            ));
        }
        let model_dir = self
            .embed_server
            .parent()
            .unwrap_or(Path::new("."))
            .join("embed-model/Xenova/paraphrase-multilingual-MiniLM-L12-v2");
        for file in [
            "config.json",
            "tokenizer.json",
            "tokenizer_config.json",
            "onnx/model.onnx",
        ] {
            let path = model_dir.join(file);
            if !path.is_file() {
                return Err(missing(
                    "EMBED_MODEL_MISSING",
                    "找不到本地 ONNX 模型文件",
                    &path,
                ));
            }
        }
        if !self.bundle.is_file() {
            return Err(missing(
                "BACKEND_BUNDLE_MISSING",
                "找不到 BaiShou 后端 bundle",
                &self.bundle,
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
}

impl HostError {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            pid: None,
            data_dir: None,
        }
    }

    fn with_pid(mut self, pid: Option<u32>) -> Self {
        self.pid = pid;
        self
    }

    fn at(mut self, data_dir: &Path, pid: Option<u32>) -> Self {
        self.data_dir = Some(data_dir.to_owned());
        self.with_pid(pid)
    }
}

fn missing(code: &str, message: &str, path: &Path) -> HostError {
    HostError::new(code, format!("{message}（{}）。", path.display()))
}

fn data_path_error(error: io::Error) -> HostError {
    HostError::new(
        "DATA_DIR_FAILED",
        format!("无法访问 BaiShou 数据目录（{error}）。"),
    )
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub pid: u32,
    pub embedding_pid: u32,
    pub port: u16,
    pub embedding_port: u16,
}

#[derive(Clone)]
struct Rpc {
    http: reqwest::Client,
    port: u16,
    token: String,
}

#[derive(Deserialize)]
struct Reply {
    ok: Option<bool>,
    result: Option<Value>,
    error: Option<String>,
    code: Option<String>,
}

impl Rpc {
    async fn call(&self, method: &str, params: Value) -> Result<Value, HostError> {
        let transport = |error: reqwest::Error| {
            HostError::new(
                "RPC_TRANSPORT_FAILED",
                format!("BaiShou RPC 通信失败（{}）。", error.without_url()),
            )
        };
        let response = self
            .http
            .post(format!("http://127.0.0.1:{}/rpc", self.port))
            // A just-completed keep-alive RPC can still be active when stdin
            // reaches EOF. The pinned backend waits for the socket before it
            // closes its databases and releases the data-root lock.
            .header(reqwest::header::CONNECTION, "close")
            .bearer_auth(&self.token)
            .json(&json!({ "method": method, "params": params }))
            .send()
            .await
            .map_err(transport)?;
        let status = response.status();
        let reply: Reply = response.json().await.map_err(transport)?;
        if status.is_success() && reply.ok == Some(true) {
            return reply
                .result
                .ok_or_else(|| HostError::new("INVALID_RPC_REPLY", "BaiShou RPC 缺少 result。"));
        }
        let message = reply
            .error
            .unwrap_or_else(|| format!("BaiShou RPC 失败（{status}）。"));
        Err(HostError::new(
            reply.code.unwrap_or_else(|| "RPC_FAILED".into()),
            message,
        ))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Vault {
    vault_name: String,
    vault_id: String,
    #[serde(skip)]
    recall_index: std::sync::Arc<Mutex<recall::Index>>,
}

struct Running {
    backend: Process,
    embedding: Process,
    _exclusive: File,
    rpc: Rpc,
    status: Status,
    embedding_token: String,
    rerank_ready: bool,
    recall_rerank: std::sync::Arc<Mutex<()>>,
    vaults: BTreeMap<String, Vault>,
    #[cfg(not(feature = "legacy-memory"))]
    pending_store_uncertain: bool,
}

enum State {
    Idle,
    Running(Running),
    Failed(HostError),
    Closed,
}

pub struct BaiShouHost {
    config: Config,
    recall_clean_score: f64,
    recall_cap: usize,
    http: reqwest::Client,
    state: Mutex<State>,
    manual_calls: RwLock<()>,
    #[cfg(not(feature = "legacy-memory"))]
    bot_gates: Mutex<BTreeMap<String, std::sync::Arc<Mutex<()>>>>,
    #[cfg(not(feature = "legacy-memory"))]
    auto_write_stop: tokio_util::sync::CancellationToken,
    #[cfg(not(feature = "legacy-memory"))]
    pending_io: std::sync::Mutex<()>,
    #[cfg(not(feature = "legacy-memory"))]
    pending_replay: Mutex<()>,
    #[cfg(not(feature = "legacy-memory"))]
    store_dialogue: Mutex<()>,
}

impl BaiShouHost {
    pub fn new(config: Config) -> Result<Self, HostError> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.startup_timeout.max(Duration::from_secs(45)))
            .build()
            .map_err(|error| {
                HostError::new(
                    "RPC_CLIENT_FAILED",
                    format!("无法初始化 BaiShou RPC 客户端（{error}）。"),
                )
            })?;
        Ok(Self {
            config,
            recall_clean_score: recall::configured_score(),
            recall_cap: std::env::var("HINO_BAISHOU_RECALL_CAP")
                .ok()
                .and_then(|value| value.parse().ok())
                .filter(|cap| (1..=RECALL_MAX_ENTRIES).contains(cap))
                .unwrap_or(RECALL_DEFAULT_CAP),
            http,
            state: Mutex::new(State::Idle),
            manual_calls: RwLock::new(()),
            #[cfg(not(feature = "legacy-memory"))]
            bot_gates: Mutex::new(BTreeMap::new()),
            #[cfg(not(feature = "legacy-memory"))]
            auto_write_stop: tokio_util::sync::CancellationToken::new(),
            #[cfg(not(feature = "legacy-memory"))]
            pending_io: std::sync::Mutex::new(()),
            #[cfg(not(feature = "legacy-memory"))]
            pending_replay: Mutex::new(()),
            #[cfg(not(feature = "legacy-memory"))]
            store_dialogue: Mutex::new(()),
        })
    }

    pub async fn status(&self) -> Result<Status, HostError> {
        let mut state = self.state.lock().await;
        // An explicit status request can retry an ordinary startup failure.
        // Keep STALE_LOCK latched until the confirmed recovery command.
        if matches!(&*state, State::Failed(error) if error.code != "STALE_LOCK") {
            *state = State::Idle;
        }
        Ok(self.running(&mut state).await?.status.clone())
    }

    pub(crate) async fn health(&self) -> (&'static str, Option<HostError>) {
        let Ok(mut state) = self.state.try_lock() else {
            return ("starting", None);
        };
        match &mut *state {
            State::Idle => ("stopped", None),
            State::Closed => ("stopped", None),
            State::Failed(error) => (
                if error.code == "STALE_LOCK" {
                    "stale_lock"
                } else {
                    "unavailable"
                },
                Some(error.clone()),
            ),
            State::Running(running) => {
                let live = running
                    .backend
                    .check("BACKEND_EXITED", "BaiShou 后端")
                    .and_then(|_| running.embedding.check("EMBED_EXITED", "本地嵌入服务"));
                match live {
                    Ok(()) => ("ready", None),
                    Err(error) => ("unavailable", Some(error)),
                }
            }
        }
    }

    async fn running<'a>(&self, state: &'a mut State) -> Result<&'a mut Running, HostError> {
        if matches!(state, State::Idle) {
            self.start(state, false).await;
        }
        if let State::Running(running) = state {
            if let Err(error) = running.backend.check("BACKEND_EXITED", "BaiShou 后端") {
                // Report the exit once. The next explicit access can do a normal start,
                // which reports a stale lock and leaves recovery to the caller.
                let _ = running.embedding.stop_embedding().await;
                *state = State::Idle;
                return Err(error);
            }
            if let Err(error) = running.embedding.check("EMBED_EXITED", "本地嵌入服务") {
                let _ = running.backend.stop_backend().await;
                *state = State::Idle;
                return Err(error);
            }
        }
        match state {
            State::Running(running) => Ok(running),
            State::Failed(error) => Err(error.clone()),
            State::Closed => Err(HostError::new("HOST_CLOSED", "BaiShou 宿主已关闭。")),
            State::Idle => unreachable!(),
        }
    }

    async fn start(&self, state: &mut State, clear_stale: bool) {
        *state = match self.boot(clear_stale).await {
            Ok(running) => State::Running(running),
            Err(error) => State::Failed(error),
        };
    }

    async fn boot(&self, clear_stale: bool) -> Result<Running, HostError> {
        let root = &self.config.data_root;
        // The handle is the lock. Windows releases it on process exit, even on a crash.
        fs::create_dir_all(root).map_err(data_path_error)?;
        let exclusive = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join(".hino-host.lock"))
            .map_err(|error| {
                if error.raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32)
                {
                    HostError::new(
                        "DATA_ROOT_IN_USE",
                        "另一 Hino 宿主已独占 BaiShou 数据目录。",
                    )
                    .at(root, None)
                } else {
                    data_path_error(error)
                }
            })?;
        self.config.check_assets()?;
        let vaults = self.load_vaults()?;
        let embedding_deadline = Instant::now() + self.config.startup_timeout;
        let embedding_token = uuid::Uuid::new_v4().simple().to_string();
        let (mut embedding, embedding_port, rerank_ready) = Process::embedding(
            &self.config,
            &self.http,
            &embedding_token,
            embedding_deadline,
        )
        .await?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let backend_deadline = Instant::now() + self.config.startup_timeout;
        let (mut backend, port) =
            match Process::backend(&self.config, &token, clear_stale, backend_deadline).await {
                Ok(ready) => ready,
                Err(error) => {
                    let _ = embedding.stop_embedding().await;
                    return Err(error);
                }
            };
        let status = Status {
            pid: backend.pid(),
            embedding_pid: embedding.pid(),
            port,
            embedding_port,
        };
        let rpc = Rpc {
            http: self.http.clone(),
            port,
            token,
        };
        let configured = timeout_at(backend_deadline, async {
            if rpc.call("ping", json!({})).await?["ok"] != true {
                return Err(HostError::new("PING_FAILED", "BaiShou 未通过鉴权 ping。"));
            }
            rpc.call(
                "config_set_model",
                json!({
                    "providerId": "local-embed",
                    "type": "openai",
                    "baseUrl": format!("http://127.0.0.1:{embedding_port}/v1"),
                    "apiKey": embedding_token,
                    "models": [MODEL_ID],
                    "embedding": {"modelId": MODEL_ID},
                    "dialogue": {"modelId": "off"}
                }),
            )
            .await?;
            Ok(())
        })
        .await
        .unwrap_or_else(|_| {
            Err(HostError::new(
                "START_TIMEOUT",
                "BaiShou 握手或模型配置超时。",
            ))
        });
        if let Err(error) = configured {
            let _ = backend.stop_backend().await;
            let _ = embedding.stop_embedding().await;
            return Err(error);
        }
        Ok(Running {
            backend,
            embedding,
            _exclusive: exclusive,
            rpc,
            status,
            embedding_token,
            rerank_ready,
            recall_rerank: std::sync::Arc::new(Mutex::new(())),
            vaults,
            #[cfg(not(feature = "legacy-memory"))]
            pending_store_uncertain: false,
        })
    }

    pub async fn clear_stale_lock_and_restart(
        &self,
        confirmed_exclusive: bool,
    ) -> Result<Status, HostError> {
        let mut state = self.state.lock().await;
        if !confirmed_exclusive
            || !matches!(&*state, State::Failed(error) if error.code == "STALE_LOCK")
        {
            return Err(HostError::new(
                "STALE_RECOVERY_NOT_CONFIRMED",
                "收到 STALE_LOCK 后，须确认旧进程已退出且当前 Hino 是此目录唯一启动方。",
            ));
        }
        // boot takes an exclusive Hino lease before launching. The backend rechecks
        // lock-owner liveness before honoring the one-shot recovery flag.
        self.start(&mut state, true).await;
        Ok(self.running(&mut state).await?.status.clone())
    }

    pub async fn shutdown(&self) -> Result<(), HostError> {
        #[cfg(not(feature = "legacy-memory"))]
        self.auto_write_stop.cancel();
        // Give already accepted manual operations time to finish before stdin EOF.
        let _drained = self.manual_calls.write().await;
        let mut state = self.state.lock().await;
        if let State::Running(mut running) = std::mem::replace(&mut *state, State::Closed) {
            let backend = running.backend.stop_backend().await;
            let embedding = running.embedding.stop_embedding().await;
            backend.and(embedding)?;
        }
        Ok(())
    }

    pub(crate) async fn pause(&self) -> Result<(), HostError> {
        let _drained = self.manual_calls.write().await;
        let mut state = self.state.lock().await;
        if matches!(&*state, State::Running(_)) {
            if let State::Running(mut running) = std::mem::replace(&mut *state, State::Idle) {
                let backend = running.backend.stop_backend().await;
                let embedding = running.embedding.stop_embedding().await;
                backend.and(embedding)?;
            }
        }
        Ok(())
    }

    async fn memory(
        &self,
        bot_id: &str,
        method: &str,
        mut params: Value,
    ) -> Result<Value, HostError> {
        if bot_id.is_empty()
            || !bot_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(HostError::new(
                "INVALID_BOT_ID",
                "BaiShou 需要有效的稳定 Bot ID。",
            ));
        }
        let _active = self.manual_calls.read().await;
        #[cfg(not(feature = "legacy-memory"))]
        let _dialogue = if method == "memory_store" {
            Some(self.store_dialogue.lock().await)
        } else {
            None
        };
        let (rpc, vault_id) = self.ensure_vault(bot_id, true).await?;
        #[cfg(not(feature = "legacy-memory"))]
        if method == "memory_store" {
            self.check_pending_session(&rpc).await?;
        }
        params["vaultId"] = json!(vault_id);
        match rpc.call(method, params).await {
            Err(error) if error.code == "RPC_TRANSPORT_FAILED" => {
                let mut state = self.state.lock().await;
                if matches!(&*state, State::Running(running) if running.rpc.port == rpc.port) {
                    self.running(&mut state).await?;
                }
                Err(error)
            }
            result => result,
        }
    }

    async fn ensure_vault(&self, bot_id: &str, start: bool) -> Result<(Rpc, String), HostError> {
        let mut state = self.state.lock().await;
        let running = if start {
            self.running(&mut state).await?
        } else if let State::Running(running) = &mut *state {
            running
        } else {
            return Err(HostError::new("HOST_UNAVAILABLE", "BaiShou 尚未就绪。"));
        };
        if !running.vaults.contains_key(bot_id) {
            let response = running
                .rpc
                .call("vault_create", json!({ "name": bot_id }))
                .await?;
            let vault_id = response["id"]
                .as_str()
                .filter(|id| !id.is_empty() && response["name"] == bot_id)
                .ok_or_else(|| {
                    HostError::new("INVALID_VAULT_REPLY", "BaiShou 返回了无效的 Vault。")
                })?;
            running.vaults.insert(
                bot_id.to_owned(),
                Vault {
                    vault_name: bot_id.to_owned(),
                    vault_id: vault_id.to_owned(),
                    recall_index: Default::default(),
                },
            );
            if let Err(error) = self.save_vaults(&running.vaults) {
                running.vaults.remove(bot_id);
                return Err(error);
            }
        }
        Ok((running.rpc.clone(), running.vaults[bot_id].vault_id.clone()))
    }

    fn load_vaults(&self) -> Result<BTreeMap<String, Vault>, HostError> {
        match fs::read(self.config.data_root.join(SIDECAR)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                HostError::new(
                    "VAULT_MAP_INVALID",
                    format!("无法解析 BaiShou Bot–Vault 映射（{error}）。"),
                )
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(map_error(error)),
        }
    }

    fn save_vaults(&self, vaults: &BTreeMap<String, Vault>) -> Result<(), HostError> {
        let root = &self.config.data_root;
        let mut file = tempfile::NamedTempFile::new_in(root).map_err(map_error)?;
        serde_json::to_writer_pretty(&mut file, vaults)
            .map_err(io::Error::other)
            .map_err(map_error)?;
        file.write_all(b"\n").map_err(map_error)?;
        file.as_file().sync_all().map_err(map_error)?;
        file.persist(root.join(SIDECAR))
            .map_err(|error| map_error(error.error))?;
        Ok(())
    }

    pub async fn store(
        &self,
        bot_id: &str,
        content: &str,
        tags: Option<Vec<String>>,
    ) -> Result<Value, HostError> {
        self.memory(
            bot_id,
            "memory_store",
            json!({ "content": content, "tags": tags }),
        )
        .await
    }

    pub async fn list(&self, bot_id: &str) -> Result<Value, HostError> {
        self.memory(bot_id, "memory_list", json!({})).await
    }

    pub async fn search(
        &self,
        bot_id: &str,
        query: &str,
        top_k: Option<u32>,
    ) -> Result<Value, HostError> {
        self.memory(
            bot_id,
            "memory_search",
            json!({ "query": query, "topK": top_k }),
        )
        .await
    }

    pub async fn delete(&self, bot_id: &str, memory_id: &str) -> Result<Value, HostError> {
        self.memory(bot_id, "memory_delete", json!({ "memoryId": memory_id }))
            .await
    }
}

fn map_error(error: io::Error) -> HostError {
    HostError::new(
        "VAULT_MAP_IO",
        format!("无法读写 BaiShou Bot–Vault 映射（{error}）。"),
    )
}
