use super::{
    policy::{self, ElementMeta, Interaction, PolicyDecision, Risk},
    runtime::{
        attach, query_tabs, required_string, BrowserManager, BrowserViewState, DownloadOwner, Live,
        Reference, State,
    },
    AgentPermissionMode,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Navigate {
        url: String,
        tab_id: Option<String>,
    },
    Tabs {
        action: TabAction,
        tab_id: Option<String>,
        url: Option<String>,
    },
    Snapshot {
        tab_id: Option<String>,
    },
    Click {
        ref_id: String,
        tab_id: Option<String>,
    },
    Type {
        ref_id: String,
        text: String,
        #[serde(default)]
        clear: bool,
        #[serde(default)]
        submit: bool,
        tab_id: Option<String>,
    },
    Press {
        key: String,
        tab_id: Option<String>,
    },
    Scroll {
        direction: Direction,
        amount: Option<u32>,
        tab_id: Option<String>,
    },
    Extract {
        #[serde(default)]
        mode: Extract,
        tab_id: Option<String>,
    },
    Takeover {
        reason: String,
        url: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabAction {
    List,
    New,
    Switch,
    Close,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
}
#[derive(Clone, Copy, Debug, Deserialize, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Extract {
    #[default]
    Text,
    Links,
    Headings,
}

impl Action {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Self::Navigate { url, .. }
        | Self::Tabs { url: Some(url), .. }
        | Self::Takeover { url: Some(url), .. } = self
        {
            policy::validate_navigation_url(url)?;
        }
        match self {
            Self::Tabs {
                action: TabAction::Switch | TabAction::Close,
                tab_id: None,
                ..
            } => Err("Switching or closing a tab requires tab_id.".into()),
            Self::Tabs {
                action: TabAction::List | TabAction::New,
                tab_id: Some(_),
                ..
            } => Err("tab_id is only valid for switching or closing a tab.".into()),
            Self::Tabs {
                action: TabAction::List | TabAction::Switch | TabAction::Close,
                url: Some(_),
                ..
            } => Err("url can only be supplied for a new tab.".into()),
            Self::Type { text, .. } if text.len() > 8192 || text.contains('\0') => {
                Err("Browser text exceeds its limit or contains NUL.".into())
            }
            Self::Takeover { reason, .. }
                if reason.trim().is_empty()
                    || reason.len() > 1024
                    || reason.chars().any(char::is_control) =>
            {
                Err("A browser takeover requires a short, single-line reason.".into())
            }
            Self::Press { key, .. }
                if !matches!(
                    key.as_str(),
                    "Enter"
                        | "Escape"
                        | "Tab"
                        | "PageUp"
                        | "PageDown"
                        | "ArrowUp"
                        | "ArrowDown"
                        | "ArrowLeft"
                        | "ArrowRight"
                        | "Home"
                        | "End"
                ) =>
            {
                Err("This browser key is unavailable to the Agent.".into())
            }
            _ => Ok(()),
        }
    }

    fn tab_id(&self) -> Option<&str> {
        match self {
            Self::Navigate { tab_id, .. }
            | Self::Snapshot { tab_id }
            | Self::Click { tab_id, .. }
            | Self::Type { tab_id, .. }
            | Self::Press { tab_id, .. }
            | Self::Scroll { tab_id, .. }
            | Self::Extract { tab_id, .. } => tab_id.as_deref(),
            _ => None,
        }
    }
}

#[derive(PartialEq, Eq)]
pub struct Approval {
    pub risk: Risk,
    pub url: String,
    pub element: String,
    generation: u64,
    revision: u64,
    target: String,
    metadata: Option<ElementMeta>,
}
pub enum Step {
    Output(Value),
    Approval(Approval),
    Takeover(u64),
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BrowserInputEvent {
    Pointer {
        phase: PointerPhase,
        x: f64,
        y: f64,
        button: Option<PointerButton>,
        buttons: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    Key {
        key: String,
        code: String,
        pressed: bool,
        modifiers: u8,
    },
    Text {
        text: String,
    },
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerPhase {
    Down,
    Up,
    Move,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Left,
    Middle,
    Right,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavAction {
    Back,
    Forward,
    Reload,
}

impl BrowserManager {
    pub async fn set_takeover(&self, active: bool) -> Result<BrowserViewState, String> {
        let mut state = self.state.lock().await;
        if state.live.is_none() {
            return Err("The browser is dormant.".into());
        }
        if active && state.takeover.is_none() {
            self.takeover_locked(&mut state, Risk::Interaction, String::new())?;
        } else if !active && state.takeover.is_some() {
            let live = state.live.as_mut().ok_or("The browser is dormant.")?;
            live.tabs = query_tabs(&live.cdp).await?;
            live.finish_private_text();
            live.private_tabs.remove(&live.page.target);
            live.file_picker = None;
            invalidate(live);
            state.takeover = None;
            self.publish(&state);
        }
        Ok(self.view())
    }

    fn takeover_locked(
        &self,
        state: &mut State,
        risk: Risk,
        reason: String,
    ) -> Result<u64, String> {
        let live = state.live.as_mut().ok_or("The browser is dormant.")?;
        live.owner = None;
        live.references.clear();
        live.revision += 1;
        live.last_active = Instant::now();
        state.sequence += 1;
        let epoch = state.sequence;
        state.takeover = Some((epoch, risk, reason));
        self.publish(state);
        Ok(epoch)
    }

    pub async fn wait_for_return(
        &self,
        epoch: u64,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let mut views = self.subscribe();
        loop {
            {
                let mut state = self.state.lock().await;
                if cancel.is_cancelled() {
                    if state
                        .takeover
                        .as_ref()
                        .is_some_and(|(current, _, _)| *current == epoch)
                    {
                        state.takeover = None;
                        if let Some(live) = state.live.as_mut() {
                            live.finish_private_text();
                            live.file_picker = None;
                        }
                        self.publish(&state);
                    }
                    return Err("The browser takeover was cancelled.".into());
                }
                if state.live.is_none() {
                    return Err("The browser closed during takeover.".into());
                }
                match &state.takeover {
                    None => return Ok(()),
                    Some((current, _, _)) if *current == epoch => {}
                    Some(_) => return Err("A different browser takeover is active.".into()),
                }
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {}
                changed = views.changed() => changed.map_err(|_| "Browser takeover state is closed.")?,
            }
        }
    }

    pub async fn user_navigate(&self, url: &str) -> Result<BrowserViewState, String> {
        let url = policy::validate_navigation_url(url)?;
        let mut state = self.state.lock().await;
        let private = state.takeover.is_some();
        let live = user_control(&mut state)?;
        if private {
            live.finish_private_text();
            live.private_tabs.insert(live.page.target.clone());
        }
        live.owner = None;
        navigate(live, url.as_str()).await?;
        self.publish(&state);
        Ok(self.view())
    }

    pub async fn user_nav_action(&self, action: NavAction) -> Result<BrowserViewState, String> {
        let mut state = self.state.lock().await;
        let live = user_control(&mut state)?;
        live.finish_private_text();
        live.owner = None;
        match action {
            NavAction::Reload => {
                let current = tab(live)?;
                if current.url != "about:blank" {
                    policy::validate_navigation_url(&current.url)?;
                }
                live.cdp
                    .call("Page.reload", Some(&live.page.session), json!({}))
                    .await?;
            }
            NavAction::Back | NavAction::Forward => {
                let history = live
                    .cdp
                    .call(
                        "Page.getNavigationHistory",
                        Some(&live.page.session),
                        json!({}),
                    )
                    .await?;
                let current = history["currentIndex"]
                    .as_i64()
                    .ok_or("Browser history has no current index.")?;
                let index = if matches!(action, NavAction::Back) {
                    current - 1
                } else {
                    current + 1
                };
                let entries = history["entries"]
                    .as_array()
                    .ok_or("Browser history is missing.")?;
                let entry = usize::try_from(index)
                    .ok()
                    .and_then(|index| entries.get(index))
                    .ok_or("There is no page in this history direction.")?;
                let url = required_string(entry, "url")?;
                if url != "about:blank" {
                    policy::validate_navigation_url(&url)?;
                }
                let id = entry["id"]
                    .as_i64()
                    .ok_or("Browser history entry has no ID.")?;
                live.cdp
                    .call(
                        "Page.navigateToHistoryEntry",
                        Some(&live.page.session),
                        json!({"entryId":id}),
                    )
                    .await?;
            }
        }
        invalidate(live);
        live.tabs = query_tabs(&live.cdp).await?;
        self.publish(&state);
        Ok(self.view())
    }

    pub async fn user_tab_action(
        &self,
        action: TabAction,
        id: Option<&str>,
        url: Option<&str>,
    ) -> Result<BrowserViewState, String> {
        Action::Tabs {
            action,
            tab_id: id.map(str::to_owned),
            url: url.map(str::to_owned),
        }
        .validate()?;
        let mut state = self.state.lock().await;
        let private = state.takeover.is_some();
        let live = user_control(&mut state)?;
        live.owner = None;
        if !matches!(action, TabAction::List) {
            live.finish_private_text();
        }
        tabs(live, action, id, url).await?;
        if private && matches!(action, TabAction::New) {
            live.private_tabs.insert(live.page.target.clone());
        }
        if live.frame.is_none() {
            self.clear_frame();
        }
        self.publish(&state);
        Ok(self.view())
    }

    pub async fn user_input(&self, event: BrowserInputEvent) -> Result<(), String> {
        let mut state = self.state.lock().await;
        if state.takeover.is_none() {
            return Err("Browser input requires manual takeover.".into());
        }
        let live = state.live.as_mut().ok_or("The browser is dormant.")?;
        // Keep input out of storage and events. In-process text masks prevent
        // the page from echoing manual input back to the model after handoff.
        live.private_tabs.insert(live.page.target.clone());
        live.owner = None;
        invalidate(live);
        let (method, params) = match event {
            BrowserInputEvent::Text { text } => {
                if text.len() > 8192 || text.contains('\0') {
                    return Err("Private browser input exceeds its limit or contains NUL.".into());
                }
                live.private_text.push_str(&text);
                ("Input.insertText", json!({"text":text}))
            }
            BrowserInputEvent::Key {
                key,
                code,
                pressed,
                modifiers,
            } => {
                if key.len() > 64
                    || code.len() > 64
                    || modifiers > 15
                    || key.chars().any(char::is_control)
                {
                    return Err("Invalid private browser key event.".into());
                }
                if pressed {
                    if matches!(key.as_str(), "Tab" | "Enter" | "Escape")
                        || key.eq_ignore_ascii_case("a") && modifiers & 6 != 0
                    {
                        live.finish_private_text();
                    } else if key == "Backspace" {
                        live.private_text.pop();
                    }
                }
                (
                    "Input.dispatchKeyEvent",
                    json!({
                        "type":if pressed {"rawKeyDown"} else {"keyUp"}, "key":key, "code":code,
                        "modifiers":modifiers,"windowsVirtualKeyCode":virtual_key(&key),
                    }),
                )
            }
            BrowserInputEvent::Pointer {
                phase,
                x,
                y,
                button,
                buttons,
            } => {
                if buttons > 7 {
                    return Err("Invalid private browser pointer buttons.".into());
                }
                let (x, y) = coordinates(live, x, y)?;
                if matches!(phase, PointerPhase::Down) {
                    live.finish_private_text();
                }
                let kind = match phase {
                    PointerPhase::Down => "mousePressed",
                    PointerPhase::Up => "mouseReleased",
                    PointerPhase::Move => "mouseMoved",
                };
                let button = match button {
                    Some(PointerButton::Left) => "left",
                    Some(PointerButton::Middle) => "middle",
                    Some(PointerButton::Right) => "right",
                    None => "none",
                };
                (
                    "Input.dispatchMouseEvent",
                    json!({"type":kind,"x":x,"y":y,"button":button,"buttons":buttons,"clickCount":1}),
                )
            }
            BrowserInputEvent::Wheel {
                x,
                y,
                delta_x,
                delta_y,
            } => {
                let (x, y) = coordinates(live, x, y)?;
                if !delta_x.is_finite() || !delta_y.is_finite() {
                    return Err("Invalid private browser scroll delta.".into());
                }
                (
                    "Input.dispatchMouseEvent",
                    json!({"type":"mouseWheel","x":x,"y":y,
                    "deltaX":delta_x.clamp(-1200.0,1200.0),"deltaY":delta_y.clamp(-1200.0,1200.0)}),
                )
            }
        };
        // CDP may include private arguments in a protocol error.
        live.cdp
            .call(method, Some(&live.page.session), params)
            .await
            .map(|_| ())
            .map_err(|_| format!("Private browser input failed in {method}."))
    }

    pub(crate) async fn file_picker_ticket(&self) -> Result<(u64, String, u64, u64), String> {
        let state = self.state.lock().await;
        let (epoch, _, _) = state
            .takeover
            .as_ref()
            .ok_or("File selection requires manual takeover.")?;
        let live = state.live.as_ref().ok_or("The browser is dormant.")?;
        let target = live.file_picker.ok_or("No browser file chooser is open.")?;
        Ok((*epoch, live.page.session.clone(), live.revision, target))
    }

    pub(crate) async fn choose_file(
        &self,
        ticket: (u64, String, u64, u64),
        path: &std::path::Path,
    ) -> Result<BrowserViewState, String> {
        let mut state = self.state.lock().await;
        if state.takeover.as_ref().map(|(epoch, _, _)| *epoch) != Some(ticket.0) {
            return Err("Manual takeover ended before file selection.".into());
        }
        let live = state.live.as_mut().ok_or("The browser is dormant.")?;
        if (live.page.session.as_str(), live.revision, live.file_picker)
            != (ticket.1.as_str(), ticket.2, Some(ticket.3))
        {
            return Err("The original browser file chooser is closed.".into());
        }
        super::no_reparse(path)
            .map_err(|_| "Browser file selection must use a local non-linked file.")?;
        if !path
            .metadata()
            .map_err(|_| "Cannot read the selected browser file.")?
            .is_file()
        {
            return Err("Select a regular file for the browser.".into());
        }
        live.private_tabs.insert(live.page.target.clone());
        live.owner = None;
        live.cdp
            .call(
                "DOM.setFileInputFiles",
                Some(&live.page.session),
                json!({
                    "backendNodeId":ticket.3,"files":[path],
                }),
            )
            .await
            .map_err(|_| "CDP rejected the private browser file selection.")?;
        live.file_picker = None;
        invalidate(live);
        self.publish(&state);
        Ok(self.view())
    }

    pub async fn agent_step(
        &self,
        action: &Action,
        mode: AgentPermissionMode,
        approved: Option<&Approval>,
        secrets: &[String],
        cancel: &CancellationToken,
    ) -> Result<Step, String> {
        self.agent_step_owned(action, mode, approved, secrets, cancel, None)
            .await
    }

    pub(crate) async fn agent_step_owned(
        &self,
        action: &Action,
        mode: AgentPermissionMode,
        approved: Option<&Approval>,
        secrets: &[String],
        cancel: &CancellationToken,
        owner: Option<&DownloadOwner>,
    ) -> Result<Step, String> {
        action.validate()?;
        let mut state = self.state.lock().await;
        if cancel.is_cancelled() {
            return Err("Browser tool call was cancelled.".into());
        }
        if state.takeover.is_some() {
            return Err("The user is controlling the browser.".into());
        }
        let live = state.live.as_mut().ok_or("The browser is dormant.")?;
        live.last_active = Instant::now();
        let mut output_masks = secrets.to_vec();
        output_masks.extend(live.private_masks.iter().cloned());
        if let Some(target) = action.tab_id() {
            // A reference belongs to the tab and snapshot where it was created.
            if matches!(action, Action::Click { .. } | Action::Type { .. })
                && target != live.page.target
            {
                return Err("Select the tab and take a fresh snapshot before interacting.".into());
            }
            select_tab(live, target).await?;
        }
        if live.frame.is_none() {
            self.clear_frame();
        }
        if let Action::Takeover { reason, url } = action {
            if let Some(url) = url {
                if live.private_tabs.contains(&live.page.target) {
                    tabs(live, TabAction::New, None, Some(url)).await?;
                } else {
                    navigate(live, url).await?;
                }
            }
            let reason = crate::claude_sdk::redact(reason, &output_masks);
            let epoch = self.takeover_locked(&mut state, Risk::Interaction, reason)?;
            return Ok(Step::Takeover(epoch));
        }
        let page = tab(live)?.clone();
        let private = live.private_tabs.contains(&live.page.target);
        if private
            && !matches!(
                action,
                Action::Tabs { .. } | Action::Navigate { .. } | Action::Snapshot { .. }
            )
        {
            let epoch = self.takeover_locked(&mut state, Risk::Unverified, String::new())?;
            return Ok(Step::Takeover(epoch));
        }
        let mut element = None;
        let mut object = None;
        let interaction = match action {
            Action::Navigate { .. } | Action::Tabs { .. } => Interaction::Navigate,
            Action::Snapshot { .. } | Action::Extract { .. } => Interaction::Read,
            Action::Scroll { .. } => Interaction::Scroll,
            Action::Click { ref_id, .. } | Action::Type { ref_id, .. } => {
                let reference = live
                    .references
                    .get(ref_id)
                    .ok_or("Browser element reference expired. Take a fresh snapshot.")?;
                if reference.revision != live.revision || reference.generation != live.generation {
                    return Err("Browser element reference expired. Take a fresh snapshot.".into());
                }
                let id = resolve(live, reference).await?;
                let fresh = metadata(live, &id).await?;
                element = Some(fresh);
                object = Some(id);
                match action {
                    Action::Type { submit: true, .. } => Interaction::Submit,
                    Action::Type { .. } => Interaction::Type,
                    _ => Interaction::Click,
                }
            }
            Action::Press { key, .. } => {
                let context = world(live).await?;
                let result = evaluate(live, context, "document.activeElement", false).await?;
                if let Some(id) = result["objectId"].as_str() {
                    element = Some(metadata(live, id).await?);
                    object = Some(id.to_owned());
                }
                if key == "Enter" {
                    Interaction::Submit
                } else {
                    Interaction::Press
                }
            }
            Action::Takeover { .. } => return Err("Unexpected browser takeover action.".into()),
        };
        match policy::evaluate_action(
            mode,
            interaction,
            &page.url,
            &page.title,
            element.as_ref(),
            false,
        ) {
            PolicyDecision::Blocked(reason) => return Err(reason.into()),
            PolicyDecision::RequireTakeover(risk) => {
                let epoch = self.takeover_locked(&mut state, risk, String::new())?;
                return Ok(Step::Takeover(epoch));
            }
            PolicyDecision::RequireApproval(risk) => {
                let ticket = Approval {
                    risk,
                    url: crate::claude_sdk::redact(&page.url, &output_masks),
                    element: element
                        .as_ref()
                        .map(|element| {
                            crate::claude_sdk::redact(element.description(), &output_masks)
                        })
                        .into_iter()
                        .collect::<String>(),
                    generation: live.generation,
                    target: live.page.target.clone(),
                    revision: live.revision,
                    metadata: element.clone(),
                };
                match approved {
                    None => return Ok(Step::Approval(ticket)),
                    Some(approved) if approved != &ticket => {
                        return Err(
                            "Browser target changed after approval. Take a fresh snapshot.".into(),
                        )
                    }
                    Some(_) => {}
                }
            }
            PolicyDecision::Allow if approved.is_some() => {
                return Err("Browser target changed after approval.".into())
            }
            PolicyDecision::Allow => {}
        }
        if cancel.is_cancelled() {
            return Err("Browser tool call was cancelled.".into());
        }
        if !matches!(interaction, Interaction::Read | Interaction::Scroll) {
            live.owner = owner.cloned().map(|mut owner| {
                owner.secrets = output_masks.clone();
                (owner, Instant::now() + Duration::from_secs(30))
            });
        }
        let data = match action {
            Action::Navigate { url, .. } => {
                if private {
                    tabs(live, TabAction::New, None, Some(url)).await?;
                } else {
                    navigate(live, url).await?;
                }
                json!({"tab_id":live.page.target})
            }
            Action::Tabs {
                action,
                tab_id,
                url,
            } => tabs(live, *action, tab_id.as_deref(), url.as_deref()).await?,
            Action::Snapshot { .. } => snapshot(live, &self.reference_sequence).await?,
            Action::Extract { mode, .. } => extract(live, *mode).await?,
            Action::Scroll {
                direction, amount, ..
            } => {
                let amount = match amount {
                    Some(amount) => (*amount).clamp(1, 1200),
                    None => 480,
                } as i64;
                let (x, y) = coordinates(live, 0.5, 0.5)?;
                live.cdp
                    .call(
                        "Input.dispatchMouseEvent",
                        Some(&live.page.session),
                        json!({
                            "type":"mouseWheel","x":x,"y":y,"deltaX":0,
                            "deltaY":if matches!(direction, Direction::Up) {-amount} else {amount},
                        }),
                    )
                    .await?;
                json!({"scrolled":true})
            }
            Action::Click { .. } => {
                let meta = element
                    .as_ref()
                    .ok_or("Browser target metadata is missing.")?;
                if meta.tag == "a" && !meta.href.is_empty() && interaction == Interaction::Click {
                    let destination = policy::validate_navigation_url(&meta.href)?;
                    navigate(live, destination.as_str()).await?;
                } else if meta.input_type == "file" {
                    let epoch = self.takeover_locked(&mut state, Risk::Upload, String::new())?;
                    return Ok(Step::Takeover(epoch));
                } else {
                    edit(live, object.as_deref(), meta, "click", "", false, false).await?;
                }
                json!({"clicked":true})
            }
            Action::Type {
                text,
                clear,
                submit,
                ..
            } => {
                let meta = element
                    .as_ref()
                    .ok_or("Browser target metadata is missing.")?;
                if !meta.editable {
                    return Err("The selected browser control is not editable.".into());
                }
                edit(live, object.as_deref(), meta, "type", text, *clear, *submit).await?;
                json!({"typed":true})
            }
            Action::Press { key, .. } => {
                if key == "Enter" && element.is_none() {
                    return Err("The browser has no verified focused element.".into());
                }
                for kind in ["rawKeyDown", "keyUp"] {
                    live.cdp.call("Input.dispatchKeyEvent", Some(&live.page.session), json!({
                        "type":kind,"key":key,"code":key,"windowsVirtualKeyCode":virtual_key(key),
                    })).await?;
                }
                invalidate(live);
                json!({"pressed":true})
            }
            Action::Takeover { .. } => return Err("Unexpected browser takeover action.".into()),
        };
        let current = tab(live)?;
        let url = if live.private_tabs.contains(&live.page.target) {
            ""
        } else {
            &current.url
        };
        let result = policy::wrap_untrusted_web_result(url, data, &output_masks);
        if live.frame.is_none() {
            self.clear_frame();
        }
        self.publish(&state);
        Ok(Step::Output(result))
    }
}

fn user_control(state: &mut State) -> Result<&mut Live, String> {
    if state.agent_busy && state.takeover.is_none() {
        return Err("Take over the browser before changing the Agent's page.".into());
    }
    let live = state.live.as_mut().ok_or("The browser is dormant.")?;
    live.last_active = Instant::now();
    Ok(live)
}

fn tab(live: &Live) -> Result<&super::runtime::BrowserTab, String> {
    live.tabs
        .iter()
        .find(|tab| tab.id == live.page.target)
        .ok_or_else(|| "The browser tab was closed.".into())
}

fn invalidate(live: &mut Live) {
    live.references.clear();
    live.revision += 1;
    live.last_active = Instant::now();
}

async fn navigate(live: &mut Live, url: &str) -> Result<(), String> {
    invalidate(live);
    let result = live
        .cdp
        .call(
            "Page.navigate",
            Some(&live.page.session),
            json!({"url":url}),
        )
        .await?;
    if let Some(error) = result["errorText"].as_str() {
        return Err(format!("Browser navigation: {error}"));
    }
    live.tabs = query_tabs(&live.cdp).await?;
    Ok(())
}

async fn select_tab(live: &mut Live, target: &str) -> Result<(), String> {
    if live.page.target != target {
        if !live.tabs.iter().any(|tab| tab.id == target) {
            return Err("The requested browser tab does not exist.".into());
        }
        let page = attach(&live.cdp, target, true).await?;
        live.cdp
            .call("Target.activateTarget", None, json!({"targetId":target}))
            .await?;
        live.cdp
            .call("Page.stopScreencast", Some(&live.page.session), json!({}))
            .await?;
        live.cdp
            .call(
                "Target.detachFromTarget",
                None,
                json!({"sessionId":live.page.session}),
            )
            .await?;
        live.page = page;
        live.file_picker = None;
        invalidate(live);
        live.frame = None;
        live.owner = None;
    }
    Ok(())
}

async fn tabs(
    live: &mut Live,
    action: TabAction,
    id: Option<&str>,
    url: Option<&str>,
) -> Result<Value, String> {
    live.tabs = query_tabs(&live.cdp).await?;
    match action {
        TabAction::List => {}
        TabAction::New => {
            let owner = live.owner.take();
            let created = live
                .cdp
                .call("Target.createTarget", None, json!({"url":"about:blank"}))
                .await?;
            let id = required_string(&created, "targetId")?;
            live.tabs = query_tabs(&live.cdp).await?;
            select_tab(live, &id).await?;
            live.owner = owner;
            if let Some(url) = url {
                navigate(live, url).await?;
            }
        }
        TabAction::Switch => select_tab(live, id.ok_or("A browser tab ID is required.")?).await?,
        TabAction::Close => {
            let id = id.ok_or("A browser tab ID is required.")?;
            if !live.tabs.iter().any(|tab| tab.id == id) {
                return Err("The requested browser tab does not exist.".into());
            }
            if live.page.target == id {
                let next = match live.tabs.iter().find(|tab| tab.id != id) {
                    Some(tab) => tab.id.clone(),
                    None => {
                        let created = live
                            .cdp
                            .call("Target.createTarget", None, json!({"url":"about:blank"}))
                            .await?;
                        let id = required_string(&created, "targetId")?;
                        live.tabs = query_tabs(&live.cdp).await?;
                        id
                    }
                };
                select_tab(live, &next).await?;
            }
            let result = live
                .cdp
                .call("Target.closeTarget", None, json!({"targetId":id}))
                .await?;
            if result["success"] == false {
                return Err("CDP refused to close the tab.".into());
            }
            live.private_tabs.remove(id);
        }
    }
    live.tabs = query_tabs(&live.cdp).await?;
    let list: Vec<_> = live
        .tabs
        .iter()
        .map(|tab| {
            if live.private_tabs.contains(&tab.id) {
                json!({"id":tab.id,"private":true})
            } else {
                json!(tab)
            }
        })
        .collect();
    Ok(json!({"active_tab":live.page.target,"tabs":list}))
}

fn coordinates(live: &Live, x: f64, y: f64) -> Result<(f64, f64), String> {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Err("Browser pointer must be within the displayed frame.".into());
    }
    let frame = live.frame.as_ref().ok_or("Waiting for a browser frame.")?;
    Ok((
        x * f64::from(frame.width.saturating_sub(1)),
        y * f64::from(frame.height.saturating_sub(1)),
    ))
}

fn virtual_key(key: &str) -> u32 {
    match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Insert" => 45,
        "Delete" => 46,
        _ if key.len() == 1 => u32::from(key.as_bytes()[0].to_ascii_uppercase()),
        _ => 0,
    }
}

async fn world(live: &Live) -> Result<u64, String> {
    let tree = live
        .cdp
        .call("Page.getFrameTree", Some(&live.page.session), json!({}))
        .await?;
    let frame = required_string(&tree["frameTree"]["frame"], "id")?;
    live.cdp
        .call(
            "Page.createIsolatedWorld",
            Some(&live.page.session),
            json!({"frameId":frame,"worldName":"HinoBrowserPolicy"}),
        )
        .await?["executionContextId"]
        .as_u64()
        .ok_or_else(|| "CDP omitted the policy execution context.".into())
}

async fn evaluate(
    live: &Live,
    context: u64,
    expression: &str,
    by_value: bool,
) -> Result<Value, String> {
    let result = live.cdp.call("Runtime.evaluate", Some(&live.page.session),
        json!({"expression":expression,"contextId":context,"returnByValue":by_value,"silent":true})).await?;
    if result.get("exceptionDetails").is_some() {
        return Err(format!(
            "Browser inspection: {}",
            result["exceptionDetails"]
        ));
    }
    Ok(result["result"].clone())
}

async fn resolve(live: &Live, reference: &Reference) -> Result<String, String> {
    let result = live
        .cdp
        .call(
            "DOM.resolveNode",
            Some(&live.page.session),
            json!({"backendNodeId":reference.backend_node,"executionContextId":reference.context}),
        )
        .await?;
    required_string(&result["object"], "objectId")
}

// The scripts below are fixed host code in a separate world. Agent arguments
// are CDP parameter values, never executable source.
const META_FUNCTION: &str = r#"function inspect() {
    const e = this;
    if (!(e instanceof Element) || !e.isConnected || e.ownerDocument !== document) return null;
    const tag = e.localName;
    const f = e.form || e.closest('form');
    const type = (e.type || e.getAttribute('type') || '').toLowerCase();
    const credential = 'input[type=password], [autocomplete*=password i], [autocomplete*=one-time-code i], [autocomplete*=cc- i], iframe[src*=captcha i], .cf-turnstile, .g-recaptcha, .h-captcha';
    const compact = (value) => String(value || '').replace(/\s+/g, ' ').trim().slice(0, 600);
    const region = e.closest('form, dialog, [role=dialog], fieldset');
    const label = Array.from(e.labels || []).map(x => x.innerText).join(' ');
    const nearby = [label, region?.getAttribute('aria-label'), region?.innerText,
        (f || document).querySelector(credential) ? 'authentication verification' : ''].join(' ');
    return {
        tag, role: compact(e.getAttribute('role') || tag),
        name: compact([e.getAttribute('aria-label'), e.getAttribute('title'), e.getAttribute('placeholder'),
            label, e.innerText, type === 'submit' || type === 'button' ? e.value : ''].join(' ')),
        inputType: type, autocomplete: compact(e.getAttribute('autocomplete')),
        formAction: compact(e.getAttribute('formaction') || f?.action), nearbyLabels: compact(nearby),
        href: tag === 'a' ? e.href : '', inForm: !!f,
        editable: !e.readOnly && (tag === 'textarea' || ['text','search','email','url','tel','number'].includes(type) && tag === 'input' || e.isContentEditable),
        disabled: e.matches(':disabled,[aria-disabled=true]') || e.closest('[inert]') !== null,
    };
}"#;

async fn call_on(live: &Live, id: &str, function: &str, arguments: Value) -> Result<Value, String> {
    let result = live.cdp.call("Runtime.callFunctionOn", Some(&live.page.session), json!({
        "objectId":id,"functionDeclaration":function,"returnByValue":true,"silent":true,"arguments":arguments,
    })).await?;
    if result.get("exceptionDetails").is_some() {
        return Err(format!(
            "Browser control inspection: {}",
            result["exceptionDetails"]
        ));
    }
    result
        .pointer("/result/value")
        .cloned()
        .ok_or_else(|| "CDP did not return the browser operation value.".into())
}

async fn metadata(live: &Live, id: &str) -> Result<ElementMeta, String> {
    let value = call_on(live, id, META_FUNCTION, json!([])).await?;
    if value.is_null() {
        return Err("Browser element detached or is in another document.".into());
    }
    serde_json::from_value(value).map_err(|error| format!("Browser element metadata: {error}"))
}

async fn edit(
    live: &mut Live,
    id: Option<&str>,
    meta: &ElementMeta,
    action: &str,
    text: &str,
    clear: bool,
    submit: bool,
) -> Result<(), String> {
    let id = id.ok_or("Browser mutation has no verified target.")?;
    let function = format!(
        r#"function(expected, action, text, clear, submit) {{
        const inspect = {META_FUNCTION};
        const current = inspect.call(this);
        if (!current || Object.keys(expected).some(key => current[key] !== expected[key])) return 'changed';
        if (action === 'click') {{
            if (current.editable) this.focus();
            else this.click();
            return 'done';
        }}
        if (submit && !this.form && !this.closest('form')) return 'no_form';
        if (this.isContentEditable) {{
            this.textContent = (clear ? '' : this.textContent) + text;
        }} else {{
            const proto = this.localName === 'textarea' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
            Object.getOwnPropertyDescriptor(proto, 'value').set.call(this, (clear ? '' : this.value) + text);
        }}
        this.dispatchEvent(new InputEvent('input', {{bubbles:true,inputType:'insertText'}}));
        if (submit) {{
            const checked = inspect.call(this);
            if (!checked || Object.keys(expected).some(key => checked[key] !== expected[key])) return 'changed';
            HTMLFormElement.prototype.requestSubmit.call(this.form || this.closest('form'));
        }}
        return 'done';
    }}"#
    );
    let result = call_on(
        live,
        id,
        &function,
        json!([
            {"value":meta},{"value":action},{"value":text},{"value":clear},{"value":submit}
        ]),
    )
    .await?;
    if result == "no_form" {
        return Err("The browser input has no associated form to submit.".into());
    }
    if result != "done" {
        return Err("Browser control changed before the action. Take a fresh snapshot.".into());
    }
    invalidate(live);
    Ok(())
}

async fn snapshot(
    live: &mut Live,
    sequence: &std::sync::atomic::AtomicU64,
) -> Result<Value, String> {
    invalidate(live);
    if live.private_tabs.contains(&live.page.target) {
        return Ok(json!({"tab_id":live.page.target,"private":true,"nodes":[]}));
    }
    let context = world(live).await?;
    let dom = live
        .cdp
        .call(
            "DOM.getFlattenedDocument",
            Some(&live.page.session),
            json!({"depth":-1,"pierce":false}),
        )
        .await?;
    let mut elements = std::collections::HashMap::new();
    for node in dom["nodes"]
        .as_array()
        .ok_or("CDP DOM snapshot has no nodes.")?
    {
        if let (Some(backend), Some(tag)) =
            (node["backendNodeId"].as_u64(), node["localName"].as_str())
        {
            if node["nodeType"] != 1 {
                continue;
            }
            let mut meta = ElementMeta {
                tag: tag.into(),
                ..Default::default()
            };
            if let Some(attrs) = node["attributes"].as_array() {
                for pair in attrs.chunks_exact(2) {
                    if let Some(value) = pair[1].as_str() {
                        match pair[0].as_str() {
                            Some("type") => meta.input_type = value.to_ascii_lowercase(),
                            Some("autocomplete") => meta.autocomplete = value.into(),
                            Some("role") => meta.role = value.into(),
                            Some("disabled") => meta.disabled = true,
                            _ => {}
                        }
                    }
                }
            }
            elements.insert(backend, meta);
        }
    }
    let ax = live
        .cdp
        .call(
            "Accessibility.getFullAXTree",
            Some(&live.page.session),
            json!({}),
        )
        .await?;
    let mut nodes = Vec::new();
    for node in ax["nodes"]
        .as_array()
        .ok_or("CDP accessibility snapshot has no nodes.")?
    {
        let backend = node["backendDOMNodeId"].as_u64();
        let meta = backend.and_then(|id| elements.get(&id));
        let reference = match (backend, meta) {
            (Some(backend), Some(meta)) => {
                let id = format!(
                    "e{}",
                    sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                );
                Some((
                    id,
                    Reference {
                        backend_node: backend,
                        context,
                        revision: live.revision,
                        generation: live.generation,
                        meta: meta.clone(),
                    },
                ))
            }
            _ => None,
        };
        if let Some(node) =
            policy::safe_node(node, meta, reference.as_ref().map(|(id, _)| id.clone()))
        {
            if let Some((id, reference)) = reference {
                live.references.insert(id, reference);
            }
            nodes.push(node);
            if nodes.len() == 250 {
                break;
            }
        }
    }
    Ok(json!({"tab_id":live.page.target,"title":tab(live)?.title,"nodes":nodes}))
}

async fn extract(live: &Live, mode: Extract) -> Result<Value, String> {
    let context = world(live).await?;
    let expression = match mode {
        Extract::Text => "document.body ? document.body.innerText.slice(0, 12000) : ''",
        Extract::Headings => "Array.from(document.querySelectorAll('h1,h2,h3,h4,h5,h6')).slice(0,150).map(e => e.innerText.slice(0,240))",
        Extract::Links => "Array.from(document.querySelectorAll('a[href]')).filter(e => /^https?:/.test(e.href)).slice(0,150).map(e => ({text:e.innerText.slice(0,240),url:e.href.slice(0,1024)}))",
    };
    let result = evaluate(live, context, expression, true).await?;
    let view = result
        .get("value")
        .ok_or("Browser extraction did not return data.")?;
    Ok(json!({"tab_id":live.page.target,"title":tab(live)?.title,"page":view}))
}
