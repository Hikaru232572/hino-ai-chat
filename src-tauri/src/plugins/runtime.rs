//! Plugin backend runtime.
//!
//! One bundled Node process per enabled server plugin. Requests are line
//! delimited JSON-RPC 2.0 over stdin/stdout. The process receives no ambient
//! Claude/agent credentials: its environment is cleared and rebuilt.
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(windows)]
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const READY_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_GRACE: Duration = Duration::from_millis(500);
const KILL_GRACE: Duration = Duration::from_secs(2);
const STDERR_LINES: usize = 8;
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_PENDING: usize = 16;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

impl Default for RuntimeStatus {
    fn default() -> Self {
        Self {
            state: "stopped".into(),
            error: None,
            pid: None,
        }
    }
}

pub struct ServerSpec {
    pub id: String,
    pub version: String,
    pub entry: PathBuf,
    pub work_dir: PathBuf,
    pub data_dir: PathBuf,
    pub config: Value,
}

pub(crate) struct Session {
    pid: u32,
    stdin: SyncSender<Vec<u8>>,
    #[cfg(windows)]
    tree: Mutex<Option<crate::codex_jobs::ProcessTree>>,
    pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    exited: Arc<Mutex<Option<String>>>,
    stopping: Arc<AtomicBool>,
    next_id: AtomicU64,
}

impl Session {
    fn send(&self, value: &Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(value).map_err(|e| format!("无法序列化插件请求：{e}"))?;
        if line.len() >= MAX_MESSAGE_BYTES {
            return Err("插件消息超过 1 MiB。".into());
        }
        line.push(b'\n');
        self.stdin.try_send(line).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => "插件后台输入队列已满。".into(),
            mpsc::TrySendError::Disconnected(_) => "插件后台已停止。".into(),
        })
    }

    pub(crate) fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if method.trim().is_empty()
            || method.len() > 120
            || matches!(method, "initialize" | "shutdown" | "config.changed")
        {
            return Err("插件后台方法名无效或为宿主保留。".into());
        }
        self.request(method, params, CALL_TIMEOUT)
    }

    fn cancel_requests(&self, reason: &str) {
        for (_, sender) in self.pending.lock().expect("plugin requests").drain() {
            let _ = sender.send(Err(reason.into()));
        }
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver): (
            Sender<Result<Value, String>>,
            Receiver<Result<Value, String>>,
        ) = mpsc::channel();
        {
            let mut pending = self.pending.lock().map_err(|_| "插件后台请求表已锁定。")?;
            if self.stopping.load(Ordering::SeqCst)
                || self.exited.lock().expect("plugin exit").is_some()
            {
                return Err("插件后台已停止。".into());
            }
            if pending.len() >= MAX_PENDING {
                return Err("插件后台请求过多。".into());
            }
            pending.insert(id, sender);
        }
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = self.send(&message) {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&id);
            }
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                Err(format!(
                    "插件后台未在 {} 秒内响应 {method}。",
                    timeout.as_secs()
                ))
            }
        }
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }
}

struct Inner {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    closing: AtomicBool,
    statuses: Mutex<HashMap<String, RuntimeStatus>>,
    app: Mutex<Option<AppHandle>>,
}

impl Inner {
    fn emit_changed(&self) {
        if let Ok(app) = self.app.lock() {
            if let Some(app) = app.as_ref() {
                let _ = app.emit("plugins-changed", ());
            }
        }
    }

    fn status(&self, id: &str) -> RuntimeStatus {
        self.statuses
            .lock()
            .map(|statuses| statuses.get(id).cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    fn set_status(&self, id: &str, status: RuntimeStatus) {
        if let Ok(mut statuses) = self.statuses.lock() {
            statuses.insert(id.to_string(), status);
        }
        self.emit_changed();
    }

    fn stderr_tail(session: &Session) -> String {
        let lines = session
            .stderr
            .lock()
            .map(|lines| lines.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        lines
            .into_iter()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn stop_session(&self, id: &str, session: Arc<Session>) -> Result<(), String> {
        session.stopping.store(true, Ordering::SeqCst);
        session.cancel_requests("插件后台正在停止。");
        if let Err(error) = session.notify("shutdown", json!({})) {
            if session.exited.lock().expect("plugin exit").is_none() {
                eprintln!("hino plugin {id} shutdown: {error}");
            }
        }
        let deadline = Instant::now() + STOP_GRACE;
        while session.exited.lock().expect("plugin exit").is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        #[cfg(windows)]
        drop(session.tree.lock().expect("plugin process tree").take());
        #[cfg(not(windows))]
        if session.exited.lock().expect("plugin exit").is_none() {
            kill_tree(session.pid)?;
        }
        let deadline = Instant::now() + KILL_GRACE;
        while session.exited.lock().expect("plugin exit").is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        if session.exited.lock().expect("plugin exit").is_none() {
            return Err(format!("插件后台进程 {} 未能结束。", session.pid));
        }
        Ok(())
    }

    fn on_exit(&self, id: &str, session: &Arc<Session>, code: Option<i32>) {
        #[cfg(windows)]
        drop(session.tree.lock().expect("plugin process tree").take());
        let tail = Self::stderr_tail(session);
        let message = format!("插件后台进程意外退出（退出代码 {code:?}）。");
        let error = if tail.is_empty() {
            message
        } else {
            format!("{message} {tail}")
        };
        {
            let mut sessions = self.sessions.lock().expect("plugin sessions");
            if sessions
                .get(id)
                .is_some_and(|current| Arc::ptr_eq(current, session))
            {
                sessions.remove(id);
                if let Some(app) = self.app.lock().expect("plugin app").as_ref() {
                    if let Some(host) = app.try_state::<super::PluginHost>() {
                        host.revoke_media(id);
                    }
                }
                let status = if session.stopping.load(Ordering::SeqCst) {
                    RuntimeStatus::default()
                } else {
                    RuntimeStatus {
                        state: "failed".into(),
                        error: Some(error.clone()),
                        pid: None,
                    }
                };
                self.set_status(id, status);
            }
        }
        *session.exited.lock().expect("plugin exit") = Some(error.clone());
        session.cancel_requests(&error);
    }
}

pub struct PluginRuntime {
    inner: Arc<Inner>,
}

impl PluginRuntime {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                sessions: Mutex::new(HashMap::new()),
                closing: AtomicBool::new(false),
                statuses: Mutex::new(HashMap::new()),
                app: Mutex::new(None),
            }),
        }
    }

    pub fn attach_app(&self, app: AppHandle) {
        if let Ok(mut slot) = self.inner.app.lock() {
            *slot = Some(app);
        }
    }

    pub fn status(&self, id: &str) -> RuntimeStatus {
        self.inner.status(id)
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.inner.status(id).state == "running"
    }

    pub fn start(&self, spec: ServerSpec) -> Result<(), String> {
        if self.inner.closing.load(Ordering::SeqCst) {
            return Err("Hino 正在退出。".into());
        }
        let node = crate::claude_sdk::bundled_node()?;
        let existing = self
            .inner
            .sessions
            .lock()
            .map_err(|_| "插件后台会话已锁定。")?
            .get(&spec.id)
            .cloned();
        if let Some(session) = existing {
            if session.exited.lock().map(|v| v.is_none()).unwrap_or(false)
                && self.is_running(&spec.id)
            {
                return Ok(());
            }
            self.inner.stop_session(&spec.id, session)?;
        }

        std::fs::create_dir_all(&spec.data_dir)
            .map_err(|e| format!("无法创建插件数据目录：{e}"))?;
        self.inner.set_status(
            &spec.id,
            RuntimeStatus {
                state: "starting".into(),
                error: None,
                pid: None,
            },
        );

        let mut command = Command::new(node);
        command
            .arg(&spec.entry)
            .current_dir(&spec.work_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_clear();
        for key in [
            "PATH",
            "PATHEXT",
            "SYSTEMROOT",
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "APPDATA",
            "LOCALAPPDATA",
            "NUMBER_OF_PROCESSORS",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command.env("HINO_PLUGIN_ID", &spec.id);
        command.env("HINO_PLUGIN_VERSION", &spec.version);
        command.env("HINO_PLUGIN_DATA", &spec.data_dir);
        #[cfg(windows)]
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW

        let mut child = command
            .spawn()
            .map_err(|e| format!("无法启动插件后台：{e}"))?;
        #[cfg(windows)]
        let tree = match crate::codex_jobs::ProcessTree::attach_handle(child.as_raw_handle()) {
            Ok(tree) => tree,
            Err(error) => {
                child
                    .kill()
                    .map_err(|kill| format!("{error}；结束进程失败：{kill}"))?;
                child
                    .wait()
                    .map_err(|wait| format!("{error}；等待进程失败：{wait}"))?;
                return Err(error);
            }
        };
        let pid = child.id();
        let mut stdin = child.stdin.take().expect("piped plugin stdin");
        let (input, output) = mpsc::sync_channel::<Vec<u8>>(MAX_PENDING);
        std::thread::spawn(move || {
            while let Ok(line) = output.recv() {
                if stdin.write_all(&line).is_err() {
                    break;
                }
            }
        });
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "插件后台缺少标准输出。".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "插件后台缺少标准错误。".to_string())?;

        let pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        let exited: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let stopping = Arc::new(AtomicBool::new(false));
        let session = Arc::new(Session {
            pid,
            stdin: input,
            #[cfg(windows)]
            tree: Mutex::new(Some(tree)),
            pending: pending.clone(),
            stderr: stderr_tail.clone(),
            exited: exited.clone(),
            stopping: stopping.clone(),
            next_id: AtomicU64::new(1),
        });

        spawn_stdout_reader(stdout, pending, stderr_tail.clone());
        spawn_stderr_reader(stderr, stderr_tail);

        {
            let mut sessions = self.inner.sessions.lock().expect("plugin sessions");
            if self.inner.closing.load(Ordering::SeqCst) {
                child
                    .kill()
                    .map_err(|error| format!("退出时清理插件后台失败：{error}"))?;
                child
                    .wait()
                    .map_err(|error| format!("退出时等待插件后台失败：{error}"))?;
                return Err("Hino 正在退出。".into());
            }
            sessions.insert(spec.id.clone(), session.clone());
        }
        let inner = self.inner.clone();
        let exit_id = spec.id.clone();
        let monitored = session.clone();
        std::thread::spawn(move || {
            let code = match child.wait() {
                Ok(status) => status.code(),
                Err(error) => {
                    eprintln!("hino plugin {exit_id} wait: {error}");
                    None
                }
            };
            inner.on_exit(&exit_id, &monitored, code);
        });

        let params = json!({
            "pluginId": spec.id,
            "version": spec.version,
            "dataDir": spec.data_dir,
            "config": spec.config,
        });
        let ready = session
            .request("initialize", params, READY_TIMEOUT)
            .and_then(|result| {
                if result.get("ok").and_then(Value::as_bool) == Some(true) {
                    Ok(())
                } else {
                    Err("插件 initialize 必须返回 {ok:true}。".into())
                }
            });
        if let Err(error) = ready {
            self.inner
                .stop_session(&spec.id, session)
                .map_err(|stop| format!("{error}；清理插件失败：{stop}"))?;
            return Err(error);
        }
        let sessions = self.inner.sessions.lock().expect("plugin sessions");
        if !sessions
            .get(&spec.id)
            .is_some_and(|active| Arc::ptr_eq(active, &session))
        {
            return Err("插件后台在启动后退出。".into());
        }
        self.inner.set_status(
            &spec.id,
            RuntimeStatus {
                state: "running".into(),
                error: None,
                pid: Some(pid),
            },
        );
        Ok(())
    }

    pub fn fail(&self, id: &str, error: String) {
        self.inner.set_status(
            id,
            RuntimeStatus {
                state: "failed".into(),
                error: Some(error),
                pid: None,
            },
        );
    }

    pub fn stop(&self, id: &str) -> Result<(), String> {
        let session = self
            .inner
            .sessions
            .lock()
            .map_err(|_| "插件后台会话已锁定。")?
            .get(id)
            .cloned();
        match session {
            Some(session) => self.inner.stop_session(id, session),
            None => {
                self.inner.set_status(
                    id,
                    RuntimeStatus {
                        state: "stopped".into(),
                        error: None,
                        pid: None,
                    },
                );
                Ok(())
            }
        }
    }

    pub fn stop_all(&self) {
        self.inner.closing.store(true, Ordering::SeqCst);
        let sessions: Vec<(String, Arc<Session>)> = self
            .inner
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .iter()
                    .map(|(id, s)| (id.clone(), s.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (id, session) in sessions {
            if let Err(error) = self.inner.stop_session(&id, session) {
                eprintln!("hino plugin {id} shutdown: {error}");
            }
        }
    }

    pub(crate) fn running_session(&self, id: &str) -> Result<Arc<Session>, String> {
        self.with_running_session(id, |session| Ok(session.clone()))
    }

    pub(crate) fn with_running_session<T>(
        &self,
        id: &str,
        use_session: impl FnOnce(&Arc<Session>) -> Result<T, String>,
    ) -> Result<T, String> {
        let sessions = self
            .inner
            .sessions
            .lock()
            .map_err(|_| "插件后台会话已锁定。")?;
        let status = self.inner.status(id);
        if status.state != "running" {
            return Err(match status.state.as_str() {
                "starting" => "插件后台正在启动，请稍后重试。".into(),
                "failed" => "插件后台已启动失败。".into(),
                _ => "插件后台未运行。".into(),
            });
        }
        use_session(sessions.get(id).ok_or("插件后台未运行。")?)
    }

    #[cfg(test)]
    fn call(&self, id: &str, method: &str, params: Value) -> Result<Value, String> {
        self.running_session(id)?.call(method, params)
    }

    pub fn notify_config(&self, id: &str, config: Value) -> Result<(), String> {
        if !self.is_running(id) {
            return Ok(());
        }
        let session = self
            .inner
            .sessions
            .lock()
            .map_err(|_| "插件后台会话已锁定。")?
            .get(id)
            .cloned()
            .ok_or_else(|| "插件后台未运行。".to_string())?;
        session.notify("config.changed", json!({ "config": config }))
    }
}

impl Default for PluginRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn spawn_stdout_reader(
    stdout: std::process::ChildStdout,
    pending: Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match (&mut reader)
                .take(MAX_MESSAGE_BYTES as u64 + 1)
                .read_line(&mut line)
            {
                Ok(0) => break,
                Ok(n) if n <= MAX_MESSAGE_BYTES => {}
                _ => {
                    push_tail(&stderr_tail, "插件后台输出超限或编码无效。".into());
                    break;
                }
            }
            if line.trim().is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                push_tail(&stderr_tail, format!("非 JSON 输出：{line}"));
                continue;
            };
            if let Some(id) = value.get("id").and_then(|id| id.as_u64()) {
                let result = if let Some(error) = value.get("error") {
                    let message = error
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("插件后台返回未知错误");
                    Err(message.to_string())
                } else {
                    Ok(value.get("result").cloned().unwrap_or(Value::Null))
                };
                if let Ok(mut map) = pending.lock() {
                    if let Some(sender) = map.remove(&id) {
                        let _ = sender.send(result);
                    }
                }
                continue;
            }
            if let Some(method) = value.get("method").and_then(|m| m.as_str()) {
                if method == "log" {
                    let message = value
                        .get("params")
                        .and_then(|params| params.get("message"))
                        .and_then(|message| message.as_str())
                        .unwrap_or("");
                    if !message.is_empty() {
                        push_tail(&stderr_tail, message.to_string());
                    }
                }
            }
        }
    });
}

fn spawn_stderr_reader(stderr: std::process::ChildStderr, tail: Arc<Mutex<VecDeque<String>>>) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        loop {
            let mut line = String::new();
            match (&mut reader).take(4096).read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if !line.trim().is_empty() {
                push_tail(&tail, line);
            }
        }
    });
}

fn push_tail(tail: &Arc<Mutex<VecDeque<String>>>, line: String) {
    let line = line.chars().take(500).collect::<String>();
    if let Ok(mut lines) = tail.lock() {
        if lines.len() >= STDERR_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

#[cfg(not(windows))]
fn kill_tree(pid: u32) -> Result<(), String> {
    let status = Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .map_err(|e| format!("无法结束插件后台进程：{e}"))?;
    if !status.success() {
        return Err(format!("结束插件后台进程失败（PID {pid}）。"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_running(runtime: &PluginRuntime, id: &str) -> RuntimeStatus {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = runtime.status(id);
            if status.state == "running" || status.state == "failed" {
                return status;
            }
            if Instant::now() > deadline {
                return status;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn starts_calls_and_stops_a_server_plugin() {
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path().join("package");
        std::fs::create_dir_all(&work).unwrap();
        let entry = work.join("server.mjs");
        std::fs::write(
            &entry,
            r#"
import { createInterface } from "node:readline";
let config = {};
const send = (value) => process.stdout.write(JSON.stringify(value) + "\n");
createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "initialize") {
    config = message.params.config;
    send({ jsonrpc: "2.0", id: message.id, result: { ok: true } });
  } else if (message.method === "note.echo") {
    send({ jsonrpc: "2.0", id: message.id, result: { text: message.params.text, config } });
  } else if (message.method === "shutdown") {
    process.exit(0);
  }
});
"#,
        )
        .unwrap();
        let runtime = PluginRuntime::new();
        runtime
            .start(ServerSpec {
                id: "backend-test".into(),
                version: "1.0.0".into(),
                entry,
                work_dir: work,
                data_dir: temp.path().join("data"),
                config: json!({ "greeting": "hello" }),
            })
            .unwrap();
        let status = wait_running(&runtime, "backend-test");
        assert_eq!(status.state, "running");
        let result = runtime
            .call("backend-test", "note.echo", json!({ "text": "ping" }))
            .unwrap();
        assert_eq!(result["text"], "ping");
        assert_eq!(result["config"]["greeting"], "hello");
        runtime.stop("backend-test").unwrap();
        assert_eq!(runtime.status("backend-test").state, "stopped");
        assert!(runtime
            .call("backend-test", "note.echo", json!({}))
            .is_err());
    }
}
