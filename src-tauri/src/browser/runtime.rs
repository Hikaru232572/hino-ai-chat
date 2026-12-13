use super::{
    cdp::{Cdp, Event},
    policy::{executable_name, validate_navigation_url, ElementMeta, Risk, CHROMIUM_ERROR_PAGE},
};
use crate::{codex_jobs::ProcessTree, models::Artifact};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::{broadcast, watch, Mutex},
};
use tokio_util::sync::CancellationToken;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    #[default]
    Dormant,
    Agent,
    Takeover,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTab {
    pub id: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BrowserFrame {
    pub jpeg: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserNotice {
    pub kind: &'static str,
    pub name: String,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserViewState {
    pub control: Control,
    pub active_tab: Option<String>,
    pub tabs: Vec<BrowserTab>,
    pub frame: Option<BrowserFrame>,
    pub takeover_reason: Option<String>,
    pub takeover_risk: Option<Risk>,
    pub agent_busy: bool,
    pub isolated_profile: bool,
    pub file_picker_pending: bool,
    pub notices: Vec<BrowserNotice>,
    pub error: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DownloadOwner {
    pub conversation: String,
    pub bot: String,
    pub run: String,
    pub message: Option<String>,
    pub secrets: Vec<String>,
}

pub(crate) struct Download {
    pub owner: DownloadOwner,
    pub path: PathBuf,
    pub name: String,
}

type Publisher = dyn Fn(Download) -> Result<Artifact, String> + Send + Sync;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    pub backend_node: u64,
    pub context: u64,
    pub revision: u64,
    pub generation: u64,
    pub meta: ElementMeta,
}

pub(crate) struct Page {
    pub session: String,
    pub target: String,
    pub main_frame: String,
}

struct DownloadEntry {
    name: String,
    blocked: bool,
    owner: Option<DownloadOwner>,
}

pub(crate) struct Live {
    pub cdp: Cdp,
    process: Option<Process>,
    downloads: tempfile::TempDir,
    pending_downloads: HashMap<String, DownloadEntry>,
    pub tabs: Vec<BrowserTab>,
    pub page: Page,
    pub last_active: Instant,
    pub frame: Option<BrowserFrame>,
    last_frame: Instant,
    pub private_tabs: HashSet<String>,
    // Volatile masks for input echoed by a page after handoff. They are owned
    // by the browser process session and are never published or persisted.
    pub(crate) private_text: String,
    pub(crate) private_masks: Vec<String>,
    pub references: HashMap<String, Reference>,
    pub revision: u64,
    pub generation: u64,
    pub owner: Option<(DownloadOwner, Instant)>,
    pub file_picker: Option<u64>,
}

impl Live {
    pub(crate) fn finish_private_text(&mut self) {
        let value = std::mem::take(&mut self.private_text);
        if value.trim().chars().count() >= 4 && !self.private_masks.contains(&value) {
            let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
            if encoded != value {
                if encoded.contains('+') {
                    self.private_masks.push(encoded.replace('+', "%20"));
                }
                self.private_masks.push(encoded);
            }
            self.private_masks.push(value);
        }
    }
}

struct Process {
    tree: ProcessTree,
    child: Child,
    _profile_lock: File,
}
impl Process {
    async fn stop(self) -> Result<(), String> {
        let Self {
            tree,
            mut child,
            _profile_lock,
        } = self;
        drop(tree);
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .map_err(|error| format!("Browser shutdown: {error}"))?
            .map_err(|error| format!("Browser wait: {error}"))?;
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub live: Option<Live>,
    pub takeover: Option<(u64, Risk, String)>,
    pub agent_busy: bool,
    pub sequence: u64,
    notices: VecDeque<BrowserNotice>,
    error: Option<String>,
}

pub struct BrowserManager {
    root: Option<PathBuf>,
    idle: Duration,
    mock: Option<String>,
    pub(crate) state: Mutex<State>,
    pub(crate) agent: Mutex<()>,
    view: watch::Sender<BrowserViewState>,
    frames: watch::Sender<Option<BrowserFrame>>,
    pub(crate) artifacts: broadcast::Sender<Artifact>,
    publisher: OnceLock<Arc<Publisher>>,
    closed: CancellationToken,
    pub(crate) reference_sequence: std::sync::atomic::AtomicU64,
}

fn context(path: &Path, error: std::io::Error) -> String {
    format!("Browser file {}: {error}", path.display())
}

pub(crate) fn no_reparse(path: &Path) -> Result<(), String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err("Browser storage requires an absolute, non-traversing path.".into());
    }
    for ancestor in path.ancestors().filter(|path| path.has_root()) {
        match fs::symlink_metadata(ancestor) {
            Ok(meta)
                if meta.file_type().is_symlink()
                    || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 =>
            {
                return Err(format!(
                    "Browser storage disallows links and reparse points: {}",
                    ancestor.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(context(ancestor, error)),
        }
    }
    Ok(())
}

pub fn isolated_profile(root: &Path, local_app_data: Option<&Path>) -> Result<PathBuf, String> {
    let path = root.join("browser-profile");
    no_reparse(&path)?;
    if let Some(local) = local_app_data {
        for profile in ["Microsoft/Edge/User Data", "Google/Chrome/User Data"] {
            let system = local.join(profile);
            let same = |prefix: &Path, path: &Path| {
                path.ancestors().any(|p| {
                    let windows_path = |p: &Path| {
                        p.to_string_lossy()
                            .trim_start_matches(r"\\?\")
                            .replace('/', "\\")
                            .to_ascii_lowercase()
                    };
                    windows_path(p) == windows_path(prefix)
                })
            };
            if same(&system, &path) {
                return Err("Browser storage cannot use the system Edge or Chrome profile.".into());
            }
        }
    }
    fs::create_dir_all(&path).map_err(|err| context(&path, err))?;
    no_reparse(&path)?;
    Ok(path)
}

fn executable(override_path: Option<&str>) -> Result<PathBuf, String> {
    let path = override_path
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HINO_BROWSER_PATH").map(PathBuf::from));
    if let Some(path) = path {
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err("Configured browser executable must be an absolute .exe path.".into());
        }
        if !path
            .metadata()
            .map_err(|error| context(&path, error))?
            .is_file()
        {
            return Err("Configured browser executable is not a file.".into());
        }
        return Ok(path);
    }
    for (suffix, roots) in [
        (
            "Microsoft/Edge/Application/msedge.exe",
            ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"],
        ),
        (
            "Google/Chrome/Application/chrome.exe",
            ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"],
        ),
    ] {
        for root in roots {
            if let Some(root) = std::env::var_os(root) {
                let path = PathBuf::from(root).join(suffix);
                match path.metadata() {
                    Ok(meta) if meta.is_file() => return Ok(path),
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(context(&path, error)),
                }
            }
        }
    }
    Err("Microsoft Edge or Google Chrome was not found. Set browser_executable_path or HINO_BROWSER_PATH.".into())
}

async fn start_process(root: &Path, override_path: Option<&str>) -> Result<(Cdp, Process), String> {
    let executable = executable(override_path)?;
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let profile = isolated_profile(root, local.as_deref())?;
    let lock = profile.join(".hino-browser.lock");
    no_reparse(&lock)?;
    let profile_lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&lock)
        .map_err(|error| context(&lock, error))?;
    let active = profile.join("DevToolsActivePort");
    no_reparse(&active)?;
    match fs::remove_file(&active) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(context(&active, error)),
    }
    let profile_arg = format!("--user-data-dir={}", profile.display());
    let mut command = Command::new(&executable);
    command
        .args([
            "--headless=new",
            &profile_arg,
            "--remote-debugging-port=0",
            "--remote-debugging-address=127.0.0.1",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-sync",
            "--disable-background-networking",
            "--disable-extensions",
            "--disable-features=PasswordManager,AutofillServerCommunication",
            "--password-store=basic",
            "--window-size=1280,820",
            "about:blank",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000)
        .kill_on_drop(true);
    // The browser process has no need for app/model credentials.
    command.env_clear().envs(
        crate::mcp_registry::SYSTEM_ENV
            .iter()
            .filter_map(|key| std::env::var_os(key).map(|value| (*key, value))),
    );
    let mut child = command
        .spawn()
        .map_err(|error| format!("Starting {}: {error}", executable.display()))?;
    let tree = ProcessTree::attach(&child)?;
    let mut stderr = BufReader::new(
        child
            .stderr
            .take()
            .ok_or("Browser stderr pipe is missing.")?,
    )
    .lines();
    let mut diagnostic = VecDeque::new();
    let endpoint = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            tokio::select! {
                line = stderr.next_line() => {
                    if let Some(line) = line.map_err(|error| format!("Browser stderr: {error}"))? {
                        if let Some(url) = line.trim().strip_prefix("DevTools listening on ") {
                            return Ok(url.to_owned());
                        }
                        diagnostic.push_back(line.chars().take(300).collect::<String>());
                        if diagnostic.len() > 10 {
                            diagnostic.pop_front();
                        }
                    } else {
                        let status = child.wait().await.map_err(|error| format!("Browser startup wait: {error}"))?;
                        return Err(format!("Browser exited ({status}): {diagnostic:?}"));
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(100)) => {
                    match fs::read_to_string(&active) {
                        Ok(contents) => {
                            no_reparse(&active)?;
                            let mut lines = contents.lines();
                            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                                let port = port.parse::<u16>().map_err(|error| format!("DevToolsActivePort: {error}"))?;
                                return Ok(format!("ws://127.0.0.1:{port}{path}"));
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::NotFound => {}
                        Err(error) => return Err(context(&active, error)),
                    }
                }
            }
        }
    }).await.map_err(|error| format!("Browser startup timed out ({error}): {diagnostic:?}"))??;
    tokio::spawn(async move {
        loop {
            match stderr.next_line().await {
                Ok(Some(_)) => {} // Browser stderr can contain sensitive URLs. It is drained, without recording it.
                Ok(None) => break,
                Err(error) => {
                    eprintln!("Browser stderr pipe: {error}");
                    break;
                }
            }
        }
    });
    let cdp = Cdp::connect(&endpoint).await?;
    Ok((
        cdp,
        Process {
            tree,
            child,
            _profile_lock: profile_lock,
        },
    ))
}

impl BrowserManager {
    pub fn new(root: PathBuf, idle: Duration) -> Arc<Self> {
        Arc::new(Self::create(Some(root), idle, None))
    }

    pub(crate) fn unconfigured() -> Arc<Self> {
        Arc::new(Self::create(None, Duration::from_secs(300), None))
    }

    pub fn mock(root: PathBuf, endpoint: String, idle: Duration) -> Result<Arc<Self>, String> {
        super::cdp::validate_endpoint(&endpoint)?;
        Ok(Arc::new(Self::create(Some(root), idle, Some(endpoint))))
    }

    fn create(root: Option<PathBuf>, idle: Duration, mock: Option<String>) -> Self {
        let (view, _) = watch::channel(BrowserViewState {
            isolated_profile: true,
            ..BrowserViewState::default()
        });
        let (frames, _) = watch::channel(None);
        let (artifacts, _) = broadcast::channel(32);
        Self {
            root,
            idle,
            mock,
            state: Mutex::new(State::default()),
            agent: Mutex::new(()),
            view,
            frames,
            artifacts,
            publisher: OnceLock::new(),
            closed: CancellationToken::new(),
            reference_sequence: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub(crate) fn set_publisher(&self, publish: Arc<Publisher>) -> Result<(), String> {
        self.publisher
            .set(publish)
            .map_err(|_| "Browser download publisher is already configured.".into())
    }

    pub fn subscribe(&self) -> watch::Receiver<BrowserViewState> {
        self.view.subscribe()
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Option<BrowserFrame>> {
        self.frames.subscribe()
    }

    pub(crate) fn clear_frame(&self) {
        self.frames.send_replace(None);
    }

    pub fn view(&self) -> BrowserViewState {
        let mut view = self.view.borrow().clone();
        view.frame = self.frames.borrow().clone();
        view
    }

    pub(crate) fn publish(&self, state: &State) {
        let (active_tab, tabs) = match &state.live {
            Some(live) => (Some(live.page.target.clone()), live.tabs.clone()),
            None => (None, Vec::new()),
        };
        self.view.send_replace(BrowserViewState {
            control: match (&state.live, &state.takeover) {
                (None, _) => Control::Dormant,
                (_, Some(_)) => Control::Takeover,
                _ => Control::Agent,
            },
            active_tab,
            tabs,
            frame: None,
            isolated_profile: true,
            takeover_reason: state.takeover.as_ref().map(|(_, _, reason)| reason.clone()),
            takeover_risk: state.takeover.as_ref().map(|(_, risk, _)| *risk),
            agent_busy: state.agent_busy,
            file_picker_pending: state.takeover.is_some()
                && state
                    .live
                    .as_ref()
                    .is_some_and(|live| live.file_picker.is_some()),
            error: state.error.clone(),
            notices: state.notices.iter().cloned().collect(),
        });
    }

    pub async fn ensure_started(
        self: &Arc<Self>,
        override_path: Option<&str>,
    ) -> Result<(), String> {
        let mut state = self.state.lock().await;
        if self.closed.is_cancelled() {
            return Err("Browser manager is shutting down.".into());
        }
        if state.live.is_some() {
            return Ok(());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("Browser storage is not configured.")?;
        let download_root = root.join("browser-downloads");
        no_reparse(&download_root)?;
        fs::create_dir_all(&download_root).map_err(|error| context(&download_root, error))?;
        no_reparse(&download_root)?;
        let downloads = tempfile::Builder::new()
            .prefix("session-")
            .tempdir_in(download_root)
            .map_err(|error| error.to_string())?;
        let (cdp, process) = match &self.mock {
            Some(endpoint) => (Cdp::connect(endpoint).await?, None),
            None => {
                let (cdp, process) = start_process(root, override_path).await?;
                (cdp, Some(process))
            }
        };
        let events = cdp.events.subscribe();
        let failure = cdp.failure.clone();
        cdp.call(
            "Browser.setDownloadBehavior",
            None,
            json!({
                "behavior":"allowAndName","downloadPath":downloads.path(),"eventsEnabled":true,
            }),
        )
        .await?;
        cdp.call("Target.setDiscoverTargets", None, json!({"discover":true}))
            .await?;
        let tabs = query_tabs(&cdp).await?;
        let target = match tabs.first() {
            Some(tab) => tab.id.clone(),
            None => required_string(
                &cdp.call("Target.createTarget", None, json!({"url":"about:blank"}))
                    .await?,
                "targetId",
            )?,
        };
        let page = attach(&cdp, &target, true).await?;
        let tabs = query_tabs(&cdp).await?;
        state.sequence += 1;
        let generation = state.sequence;
        state.error = None;
        state.live = Some(Live {
            cdp,
            process,
            downloads,
            tabs,
            page,
            last_active: Instant::now(),
            frame: None,
            last_frame: Instant::now() - Duration::from_secs(1),
            pending_downloads: HashMap::new(),
            private_tabs: HashSet::new(),
            private_text: String::new(),
            private_masks: Vec::new(),
            references: HashMap::new(),
            revision: 0,
            generation,
            owner: None,
            file_picker: None,
        });
        self.publish(&state);
        tokio::spawn(worker(Arc::downgrade(self), generation, events, failure));
        Ok(())
    }

    pub(crate) async fn stop_locked(&self, state: &mut State) -> Result<(), String> {
        let live = state.live.take();
        state.takeover = None;
        self.frames.send_replace(None);
        self.publish(state);
        if let Some(live) = live {
            drop(live.cdp);
            if let Some(process) = live.process {
                process.stop().await?;
            }
            live.downloads
                .close()
                .map_err(|error| format!("Browser quarantine cleanup: {error}"))?;
        }
        Ok(())
    }

    pub async fn stop(&self) -> Result<(), String> {
        let mut state = self.state.lock().await;
        self.stop_locked(&mut state).await
    }

    pub async fn shutdown(&self) -> Result<(), String> {
        self.closed.cancel();
        self.stop().await
    }

    pub(crate) fn report(&self, state: &mut State, error: String) {
        state.error = Some(error);
        self.publish(state);
    }
}

pub(crate) fn required_string(value: &Value, field: &str) -> Result<String, String> {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("CDP response omitted {field}."))
}

pub(crate) async fn query_tabs(cdp: &Cdp) -> Result<Vec<BrowserTab>, String> {
    let result = cdp.call("Target.getTargets", None, json!({})).await?;
    result["targetInfos"]
        .as_array()
        .ok_or("CDP omitted the target list.")?
        .iter()
        .filter(|target| target["type"] == "page")
        .map(|target| {
            Ok(BrowserTab {
                id: required_string(target, "targetId")?,
                url: target["url"]
                    .as_str()
                    .ok_or("CDP omitted a tab URL.")?
                    .to_owned(),
                title: target["title"]
                    .as_str()
                    .ok_or("CDP omitted a tab title.")?
                    .to_owned(),
            })
        })
        .collect()
}

pub(crate) async fn attach(cdp: &Cdp, target: &str, screencast: bool) -> Result<Page, String> {
    let attach = cdp
        .call(
            "Target.attachToTarget",
            None,
            json!({"targetId":target,"flatten":true}),
        )
        .await?;
    let session = required_string(&attach, "sessionId")?;
    cdp.call("Page.enable", Some(&session), json!({})).await?;
    cdp.call("DOM.enable", Some(&session), json!({})).await?;
    cdp.call(
        "Page.setInterceptFileChooserDialog",
        Some(&session),
        json!({"enabled":true}),
    )
    .await?;
    cdp.call(
        "Fetch.enable",
        Some(&session),
        json!({"patterns":[{"urlPattern":"*","resourceType":"Document"}]}),
    )
    .await?;
    let tree = cdp
        .call("Page.getFrameTree", Some(&session), json!({}))
        .await?;
    let main_frame = required_string(&tree["frameTree"]["frame"], "id")?;
    if screencast {
        cdp.call(
            "Page.startScreencast",
            Some(&session),
            json!({
                "format":"jpeg","quality":70,"maxWidth":1280,"maxHeight":820,"everyNthFrame":1,
            }),
        )
        .await?;
    }
    Ok(Page {
        session,
        target: target.into(),
        main_frame,
    })
}

async fn worker(
    manager: Weak<BrowserManager>,
    generation: u64,
    mut events: broadcast::Receiver<Event>,
    mut failure: watch::Receiver<Option<String>>,
) {
    let mut idle = tokio::time::interval(Duration::from_millis(200));
    loop {
        let next = tokio::select! {
            event = events.recv() => Some(event.map_err(|error| format!("Browser event delivery: {error}"))),
            change = failure.changed() => {
                let diagnostic = match failure.borrow().clone() {
                    Some(error) => error,
                    None => match change { Ok(()) => String::from("CDP reported a connection failure."), Err(error) => error.to_string() },
                };
                Some(Err(diagnostic))
            }
            _ = idle.tick() => None,
        };
        let Some(manager) = manager.upgrade() else {
            break;
        };
        let mut state = manager.state.lock().await;
        if !state
            .live
            .as_ref()
            .is_some_and(|live| live.generation == generation)
        {
            break;
        }
        let result = match next {
            Some(Ok(event)) => handle_event(&manager, &mut state, event).await,
            Some(Err(error)) => Err(error),
            None => {
                if !state.agent_busy
                    && state.takeover.is_none()
                    && state
                        .live
                        .as_ref()
                        .is_some_and(|live| live.last_active.elapsed() >= manager.idle)
                {
                    if let Err(error) = manager.stop_locked(&mut state).await {
                        manager.report(&mut state, error);
                    }
                    break;
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            let message = match manager.stop_locked(&mut state).await {
                Ok(()) => error,
                Err(cleanup) => format!("{error}; {cleanup}"),
            };
            manager.report(&mut state, message);
            break;
        }
    }
}

async fn handle_event(
    manager: &BrowserManager,
    state: &mut State,
    event: Event,
) -> Result<(), String> {
    let live = state
        .live
        .as_mut()
        .ok_or("Browser closed while delivering an event.")?;
    let params = event.params;
    match event.method.as_str() {
        "Page.screencastFrame" if event.session.as_deref() == Some(&live.page.session) => {
            if live.last_frame.elapsed() < Duration::from_millis(80) {
                return Ok(());
            }
            let dimension = |key| {
                params["metadata"][key]
                    .as_f64()
                    .filter(|value| *value > 0.0 && *value <= 16384.0)
                    .map(|value| value.round() as u32)
                    .ok_or("CDP frame is missing valid viewport dimensions.")
            };
            let frame = BrowserFrame {
                jpeg: required_string(&params, "data")?,
                width: dimension("deviceWidth")?,
                height: dimension("deviceHeight")?,
            };
            live.frame = Some(frame.clone());
            live.last_frame = Instant::now();
            manager.frames.send_replace(Some(frame));
            return Ok(());
        }
        "Page.frameNavigated" | "Page.navigatedWithinDocument"
            if event.session.as_deref() == Some(&live.page.session) =>
        {
            let url = if event.method == "Page.frameNavigated" {
                if params.pointer("/frame/parentId").is_some() {
                    return Ok(());
                }
                if let Some(id) = params.pointer("/frame/id").and_then(Value::as_str) {
                    live.page.main_frame = id.to_owned();
                }
                params.pointer("/frame/url")
            } else {
                if params["frameId"]
                    .as_str()
                    .is_some_and(|id| id != live.page.main_frame)
                {
                    return Ok(());
                }
                params.get("url")
            };
            live.finish_private_text();
            live.references.clear();
            live.file_picker = None;
            live.revision += 1;
            if let Some(url) = url.and_then(Value::as_str) {
                if !matches!(url, "about:blank" | CHROMIUM_ERROR_PAGE)
                    && validate_navigation_url(url).is_err()
                {
                    return Err(
                        "Browser reported navigation outside the allowed Web protocols.".into(),
                    );
                }
            }
            live.tabs = query_tabs(&live.cdp).await?;
        }
        "Page.fileChooserOpened"
            if event.session.as_deref() == Some(&live.page.session) && state.takeover.is_some() =>
        {
            live.file_picker = Some(
                params["backendNodeId"]
                    .as_u64()
                    .ok_or("CDP file chooser did not identify a control.")?,
            );
        }
        "Target.targetCreated" | "Target.targetDestroyed" | "Target.targetInfoChanged" => {
            if event.method == "Target.targetCreated"
                && (state.takeover.is_some()
                    || params["targetInfo"]["openerId"]
                        .as_str()
                        .is_some_and(|opener| live.private_tabs.contains(opener)))
            {
                live.private_tabs
                    .insert(required_string(&params["targetInfo"], "targetId")?);
            }
            live.tabs = query_tabs(&live.cdp).await?;
            if !live.tabs.iter().any(|tab| tab.id == live.page.target) {
                let target = match live.tabs.first() {
                    Some(tab) => tab.id.clone(),
                    None => required_string(
                        &live
                            .cdp
                            .call("Target.createTarget", None, json!({"url":"about:blank"}))
                            .await?,
                        "targetId",
                    )?,
                };
                live.page = attach(&live.cdp, &target, true).await?;
                live.references.clear();
                live.revision += 1;
                live.frame = None;
                manager.frames.send_replace(None);
            }
        }
        "Browser.downloadWillBegin" => {
            let guid = download_id(&params)?;
            let name = required_string(&params, "suggestedFilename")?;
            let blocked = !valid_filename(&name) || executable_name(&name);
            let owner = if state.takeover.is_none()
                && params["frameId"].as_str() == Some(&live.page.main_frame)
                && !live.private_tabs.contains(&live.page.target)
            {
                live.owner
                    .as_ref()
                    .filter(|(_, until)| Instant::now() < *until)
                    .map(|(owner, _)| owner.clone())
            } else {
                None
            };
            if blocked {
                live.cdp
                    .call("Browser.cancelDownload", None, json!({"guid":guid}))
                    .await?;
                remove_download(live.downloads.path(), &guid)?;
                record(&mut state.notices, "blocked", &name);
            }
            live.pending_downloads.insert(
                guid,
                DownloadEntry {
                    name,
                    blocked,
                    owner,
                },
            );
        }
        "Browser.downloadProgress" => {
            let guid = download_id(&params)?;
            let status = required_string(&params, "state")?;
            if status != "inProgress" {
                let Some(entry) = live.pending_downloads.remove(&guid) else {
                    remove_download(live.downloads.path(), &guid)?;
                    return Err("Browser download completed without a tracked start event.".into());
                };
                if entry.blocked || status != "completed" {
                    remove_download(live.downloads.path(), &guid)?;
                    if !entry.blocked {
                        record(&mut state.notices, "cancelled", &entry.name);
                    }
                } else {
                    let path = live.downloads.path().join(&guid);
                    if executable_contents(&path)? {
                        remove_download(live.downloads.path(), &guid)?;
                        record(&mut state.notices, "blocked", &entry.name);
                    } else if let (Some(owner), Some(publish)) =
                        (entry.owner, manager.publisher.get())
                    {
                        let artifact = publish(Download {
                            owner,
                            path,
                            name: entry.name.clone(),
                        })?;
                        if manager.artifacts.send(artifact).is_err() {
                            // Registration is durable even if the turn has already stopped listening.
                        }
                        record(&mut state.notices, "completed", &entry.name);
                    } else {
                        record(&mut state.notices, "isolated", &entry.name);
                    }
                }
            }
        }
        _ => return Ok(()),
    }
    manager.publish(state);
    Ok(())
}

fn download_id(params: &Value) -> Result<String, String> {
    let id = required_string(params, "guid")?;
    if id.len() > 64
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("CDP supplied an invalid download identifier.".into());
    }
    Ok(id)
}

fn valid_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '<', '>', '|', '"', '*', '?'])
        && !name.chars().any(char::is_control)
}

fn remove_download(root: &Path, guid: &str) -> Result<(), String> {
    for name in [guid.to_owned(), format!("{guid}.crdownload")] {
        let path = root.join(name);
        no_reparse(&path)?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(context(&path, error)),
        }
    }
    Ok(())
}

fn executable_contents(path: &Path) -> Result<bool, String> {
    no_reparse(path)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| context(path, error))?;
    let mut bytes = Vec::new();
    file.take(8)
        .read_to_end(&mut bytes)
        .map_err(|error| context(path, error))?;
    Ok([
        b"MZ".as_slice(),
        b"\x7fELF",
        b"#!",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ]
    .iter()
    .any(|magic| bytes.starts_with(magic)))
}

fn record(notices: &mut VecDeque<BrowserNotice>, kind: &'static str, name: &str) {
    if notices.len() == 8 {
        notices.pop_front();
    }
    notices.push_back(BrowserNotice {
        kind,
        name: name.chars().take(180).collect(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    #[tokio::test]
    async fn browser_job_shutdown_reaps_the_mock_process_tree() {
        let node = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/agent-sdk/node.exe");
        let node_code = r#"
            const { spawn } = require('node:child_process');
            process.stdin.once('data', () => {
                const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)']);
                console.log(child.pid);
                setInterval(() => {}, 1000);
            });
        "#;
        let mut child = Command::new(node)
            .args(["-e", node_code])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let tree = ProcessTree::attach(&child).unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"start")
            .await
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let pid = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!handle.is_null());
        Process {
            tree,
            child,
            _profile_lock: tempfile::tempfile().unwrap(),
        }
        .stop()
        .await
        .unwrap();
        unsafe {
            assert_eq!(WaitForSingleObject(handle, 1000), WAIT_OBJECT_0);
            assert_ne!(CloseHandle(handle), 0);
        }
    }
}
