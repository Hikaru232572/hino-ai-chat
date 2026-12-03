use super::{recall::rerank_scores, Config, HostError, MODEL_ID};
use crate::codex_jobs::ProcessTree;
use serde_json::{json, Value};
use std::{net::TcpListener, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::oneshot,
    task::JoinHandle,
    time::{timeout, timeout_at, Instant},
};

pub(super) struct Process {
    child: Child,
    _job: ProcessTree,
    stderr: JoinHandle<Diagnostics>,
}

#[derive(Default)]
struct Diagnostics {
    stale_lock: bool,
    orphan_pid: Option<u32>,
    root_in_use: bool,
    address_in_use: bool,
}

impl Diagnostics {
    fn observe(&mut self, line: &str) {
        let fatal = line.strip_prefix("BACKEND_FATAL ").or_else(|| {
            line.split_once("[backend] startup failed ")
                .map(|(_, rest)| rest)
        });
        if let Some(fatal) = fatal {
            if let Some(detail) = fatal.strip_prefix("Error: STALE_LOCK: ") {
                self.stale_lock = true;
                self.orphan_pid = detail
                    .rsplit_once("，记录 pid=")
                    .and_then(|(_, tail)| tail.split_whitespace().next())
                    .and_then(|pid| pid.parse().ok());
            }
            self.root_in_use |= fatal.starts_with("Error: DATA_ROOT_IN_USE:");
        }
        self.address_in_use |= line.trim_start().starts_with("Error: listen EADDRINUSE:");
    }
}

#[derive(Clone, Copy)]
enum Service {
    Backend,
    Embedding { port: u16 },
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Backend => "backend",
            Self::Embedding { .. } => "embedding",
        }
    }
    fn reading_port(self, line: &str) -> Option<u16> {
        match self {
            Self::Backend => line.strip_prefix("BACKEND_READY port=")?.parse().ok(),
            Self::Embedding { port } => {
                let address = line.strip_prefix("[embed-server] listening on http://127.0.0.1:")?;
                let (actual, _) = address.split_once(' ')?;
                (actual.parse::<u16>().ok()? == port).then_some(port)
            }
        }
        .filter(|port| *port != 0)
    }

    fn failure(self, diagnostics: Diagnostics, data_root: &Path) -> HostError {
        match self {
            Self::Backend if diagnostics.stale_lock => HostError::new(
                "STALE_LOCK",
                "BaiShou 的数据目录留有陈旧锁，需要确认独占后显式恢复。",
            )
            .at(data_root, diagnostics.orphan_pid),
            Self::Backend if diagnostics.root_in_use => {
                HostError::new("DATA_ROOT_IN_USE", "BaiShou 数据目录已被占用。").at(data_root, None)
            }
            Self::Backend => HostError::new("BACKEND_START_FAILED", "BaiShou 后端在就绪前退出。"),
            Self::Embedding { .. } if diagnostics.address_in_use => {
                HostError::new("EMBED_PORT_IN_USE", "本地嵌入服务端口已被占用。")
            }
            Self::Embedding { .. } => {
                HostError::new("EMBED_START_FAILED", "本地嵌入服务在就绪前退出。")
            }
        }
    }
}

impl Process {
    pub(super) async fn backend(
        config: &Config,
        token: &str,
        clear_stale: bool,
        deadline: Instant,
    ) -> Result<(Self, u16), HostError> {
        let mut command = Command::new(&config.node);
        if let Some(support) = &config.runtime_support {
            command
                .arg("--require")
                .arg(support.join("backend-preload.cjs"));
        }
        command
            .arg(&config.bundle)
            .arg("--data-root")
            .arg(&config.data_root)
            .args(["--port", "0"])
            .env("BMB_TOKEN", token)
            .env_remove("BMB_VAULT_ROOT")
            .env_remove("BMB_NO_STDIN_EXIT")
            .env_remove("BMB_HEARTBEAT_MS")
            .env_remove("BACKEND_HEARTBEAT_TIMEOUT_MS")
            .env_remove("BMB_CLEAR_STALE_LOCK");
        if clear_stale {
            command.env("BMB_CLEAR_STALE_LOCK", "1");
        }
        Self::launch(command, Service::Backend, &config.data_root, deadline).await
    }

    pub(super) async fn embedding(
        config: &Config,
        http: &reqwest::Client,
        token: &str,
        deadline: Instant,
    ) -> Result<(Self, u16, bool), HostError> {
        let model = config
            .rerank_model
            .as_ref()
            .filter(|_| config.runtime_support.is_some());
        let attempt = |port: u16| {
            let mut command = Command::new(&config.node);
            if let Some(support) = &config.runtime_support {
                command.arg(support.join("embed-guard.cjs"));
            }
            command
                .arg(&config.embed_server)
                .arg(port.to_string())
                .env("EMBED_MODEL_ID", MODEL_ID)
                .env("HINO_EMBED_TOKEN", token)
                .env_remove("HINO_RERANK_MODEL_DIR");
            if let Some(model) = model {
                command.env("HINO_RERANK_MODEL_DIR", model);
            }
            Self::launch(
                command,
                Service::Embedding { port },
                &config.data_root,
                deadline,
            )
        };
        let first_port = if config.embed_port == 0 {
            free_port()?
        } else {
            config.embed_port
        };
        let (process, port) = match attempt(first_port).await {
            Err(error) if error.code == "EMBED_PORT_IN_USE" => attempt(free_port()?).await?,
            result => result?,
        };
        let base = format!("http://127.0.0.1:{port}");
        // /health confirms the server is listening. Its model loads lazily on the first request.
        let ready =
            timeout_at(deadline, async {
                let health: Value = http
                    .get(format!("{base}/health"))
                    .bearer_auth(token)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                if health["ok"] != true || health["model"] != MODEL_ID {
                    return Ok(false);
                }
                let response: Value = http.post(format!("{base}/v1/embeddings"))
                .bearer_auth(token)
                .json(&json!({"model": MODEL_ID, "input": "Hino local embedding readiness probe"}))
                .send().await?.error_for_status()?.json().await?;
                Ok::<_, reqwest::Error>(response["data"][0]["embedding"].as_array().is_some_and(
                    |vector| vector.len() == 384 && vector.iter().all(Value::is_number),
                ))
            })
            .await;
        if !matches!(ready, Ok(Ok(true))) {
            return Err(HostError::new(
                "EMBED_MODEL_UNAVAILABLE",
                "本地嵌入服务未通过健康检查或 ONNX 模型加载失败。",
            ));
        }
        let rerank_ready = if model.is_some() {
            let probe_deadline = deadline.min(Instant::now() + Duration::from_secs(8));
            let ready = matches!(
                timeout_at(
                    probe_deadline,
                    rerank_scores(
                        http,
                        &base,
                        token,
                        "Where is the green box?",
                        &["The green box is on the shelf."]
                    )
                )
                .await,
                Ok(Some(_))
            );
            if !ready {
                eprintln!("BaiShou local reranker unavailable at startup; using cosine recall");
            }
            ready
        } else {
            false
        };
        Ok((process, port, rerank_ready))
    }

    async fn launch(
        mut command: Command,
        service: Service,
        data_root: &Path,
        deadline: Instant,
    ) -> Result<(Self, u16), HostError> {
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                HostError::new(
                    "NODE_START_FAILED",
                    format!("无法启动 Node.js（{error}）。"),
                )
            })?;
        let job = ProcessTree::attach(&child)
            .map_err(|message| HostError::new("JOB_ATTACH_FAILED", message))?;
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
        let (ready_tx, ready_rx) = oneshot::channel();
        let log_level = std::env::var("HINO_BAISHOU_LOG_LEVEL").unwrap_or_default();
        let log_info = log_level == "info";
        let log_warning = matches!(log_level.as_str(), "warn" | "info");
        let log_error = log_level != "off";
        tokio::spawn(async move {
            let mut ready_tx = Some(ready_tx);
            while let Ok(Some(line)) = stdout.next_line().await {
                if let Some(port) = service.reading_port(&line) {
                    if let Some(tx) = ready_tx.take() {
                        if log_info {
                            eprintln!("BaiShou {} listening on loopback:{port}", service.name());
                        }
                        let _ = tx.send(port);
                    }
                }
            }
        });
        let stderr = tokio::spawn(async move {
            let mut diagnostics = Diagnostics::default();
            while let Ok(Some(line)) = stderr.next_line().await {
                diagnostics.observe(&line);
                if log_error && line.starts_with("BACKEND_FATAL ") {
                    eprintln!("BaiShou {} reported a fatal error", service.name());
                } else if log_warning && line.contains(" [warn] ") {
                    eprintln!("BaiShou {} reported a warning", service.name());
                }
            }
            diagnostics
        });
        let mut process = Self {
            child,
            _job: job,
            stderr,
        };
        match timeout_at(deadline, ready_rx).await {
            Ok(Ok(port)) => Ok((process, port)),
            Ok(Err(_)) => {
                let diagnostics = timeout_at(deadline, async {
                    let _ = process.child.wait().await;
                    (&mut process.stderr).await.unwrap_or_default()
                })
                .await
                .map_err(|_| HostError::new("START_TIMEOUT", "等待 BaiShou 子进程退出超时。"))?;
                Err(service.failure(diagnostics, data_root))
            }
            Err(_) => {
                if matches!(service, Service::Backend) {
                    let _ = process.stop_backend().await;
                }
                Err(HostError::new(
                    "START_TIMEOUT",
                    "等待 BaiShou 子进程就绪超时。",
                ))
            }
        }
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id().expect("process has not been reaped")
    }

    pub(super) fn check(&mut self, exit_code: &str, label: &str) -> Result<(), HostError> {
        let pid = self.child.id();
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => Err(HostError::new(
                exit_code,
                format!("{label}进程已退出（{status}）。"),
            )
            .with_pid(pid)),
            Err(error) => Err(HostError::new(
                "CHILD_WAIT_FAILED",
                format!("无法读取{label}退出状态（{error}）。"),
            )),
        }
    }

    pub(super) async fn stop_backend(&mut self) -> Result<(), HostError> {
        drop(self.child.stdin.take());
        match timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            result => {
                let _ = self.child.kill().await;
                Err(HostError::new(
                    "BACKEND_STOP_FAILED",
                    format!("BaiShou 后端未正常退出（{result:?}）。"),
                ))
            }
        }
    }

    pub(super) async fn stop_embedding(&mut self) -> Result<(), HostError> {
        self.child.kill().await.map_err(|error| {
            HostError::new(
                "EMBED_STOP_FAILED",
                format!("无法停止本地嵌入服务（{error}）。"),
            )
        })
    }
}

fn free_port() -> Result<u16, HostError> {
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| {
            HostError::new(
                "EMBED_PORT_UNAVAILABLE",
                format!("无法分配本地嵌入端口（{error}）。"),
            )
        })
}
