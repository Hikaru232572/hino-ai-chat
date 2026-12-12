use super::{extract_tool_result_text, redact_json_value, MAX_BLOCK_TEXT_BYTES};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    InProgress,
    Completed,
}

impl Status {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "in_progress" | "running" => Some(Self::InProgress),
            "completed" | "done" => Some(Self::Completed),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    id: String,
    content: String,
    status: Status,
    active_form: Option<String>,
}

enum PendingTask {
    Create,
    Update(TaskUpdate),
}

enum TaskStatusChange {
    Set(Status),
    Delete,
}

struct TaskUpdate {
    id: String,
    status: Option<TaskStatusChange>,
    subject: Option<String>,
    active_form: Option<String>,
}

impl TaskUpdate {
    fn parse(input: &Value) -> Option<Self> {
        let status = match input.get("status") {
            Some(value) if value == "deleted" => Some(TaskStatusChange::Delete),
            Some(value) => Some(TaskStatusChange::Set(Status::parse(value.as_str()?)?)),
            None => None,
        };
        let subject = match input.get("subject") {
            Some(_) => Some(required_text(input, "subject")?),
            None => None,
        };
        Some(Self {
            id: task_id(&input["taskId"])?,
            status,
            subject,
            active_form: optional_text(input, "activeForm")?,
        })
    }
}

pub(super) enum StartOutcome {
    Unrecognized,
    Tracked,
    Updated,
}

#[derive(Default)]
pub(super) struct Progress {
    todos: Option<Vec<Step>>,
    plan: Option<String>,
    calls: HashMap<String, Option<PendingTask>>,
}

fn task_id(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|id| id.to_string()))
}

fn required_text(input: &Value, field: &str) -> Option<String> {
    input[field]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn optional_text(input: &Value, field: &str) -> Option<Option<String>> {
    match input.get(field) {
        Some(value) => Some(Some(value.as_str()?.to_owned())),
        None => Some(None),
    }
}

fn todo_steps(input: &Value) -> Option<Vec<Step>> {
    input["todos"]
        .as_array()?
        .iter()
        .enumerate()
        .map(|(index, item)| {
            Some(Step {
                id: match item.get("id") {
                    Some(value) => task_id(value)?,
                    None => format!("todo-{index}"),
                },
                content: required_text(item, "content")?,
                status: Status::parse(item["status"].as_str()?)?,
                active_form: optional_text(item, "activeForm")?,
            })
        })
        .collect()
}

fn initial_task(call: &str, input: &Value) -> Option<Step> {
    Some(Step {
        id: call.to_owned(),
        content: required_text(input, "subject")?,
        status: Status::Pending,
        active_form: optional_text(input, "activeForm")?,
    })
}

fn created_task_id(result: &Value, content: &Value) -> Option<String> {
    if let Some(id) = task_id(&result["task"]["id"]).or_else(|| task_id(&result["taskId"])) {
        return Some(id);
    }
    let text = extract_tool_result_text(content);
    if let Ok(value) = serde_json::from_str::<Value>(&text) {
        return task_id(&value["task"]["id"]).or_else(|| task_id(&value["taskId"]));
    }
    let (id, _) = text
        .trim()
        .strip_prefix("Task #")?
        .split_once(" created successfully")?;
    (!id.is_empty()).then(|| id.to_owned())
}

impl Progress {
    pub(super) fn start(&mut self, name: &str, call: &str, input: &Value) -> StartOutcome {
        use StartOutcome::{Tracked, Unrecognized, Updated};
        if self.calls.contains_key(call) {
            return Tracked;
        }
        let (pending, outcome) = match name {
            "TodoWrite" => {
                let Some(steps) = todo_steps(input) else {
                    return Unrecognized;
                };
                self.todos = Some(steps);
                (None, Updated)
            }
            "TaskCreate" => {
                let Some(step) = initial_task(call, input) else {
                    return Unrecognized;
                };
                self.todos.get_or_insert_with(Vec::new).push(step);
                (Some(PendingTask::Create), Updated)
            }
            "TaskUpdate" => {
                let Some(update) = TaskUpdate::parse(input) else {
                    return Unrecognized;
                };
                (Some(PendingTask::Update(update)), Tracked)
            }
            "ExitPlanMode" => {
                if self.todos.is_some() {
                    (None, Tracked)
                } else if let Some(plan) = input["plan"]
                    .as_str()
                    .filter(|plan| !plan.trim().is_empty())
                {
                    self.plan = Some(plan.to_owned());
                    (None, Updated)
                } else {
                    (None, Tracked)
                }
            }
            _ => return Unrecognized,
        };
        self.calls.insert(call.to_owned(), pending);
        outcome
    }

    pub(super) fn finish_tool(&mut self, call: &str, item: &Value, result: &Value) -> bool {
        let Some(pending) = self.calls.get_mut(call).and_then(Option::take) else {
            return false;
        };
        let Some(steps) = &mut self.todos else {
            return false;
        };
        let success = item["is_error"] != true;
        match pending {
            PendingTask::Create => {
                let Some(index) = steps.iter().position(|step| step.id == call) else {
                    // A later TodoWrite is a complete replacement of the list.
                    return false;
                };
                if !success {
                    steps.remove(index);
                    return true;
                }
                let Some(id) = created_task_id(result, &item["content"]) else {
                    return false;
                };
                steps[index].id = id;
                true
            }
            PendingTask::Update(update) if success => {
                let Some(index) = steps.iter().position(|step| step.id == update.id) else {
                    // Resumed SDK sessions can update tasks created on an earlier turn.
                    return false;
                };
                if matches!(update.status, Some(TaskStatusChange::Delete)) {
                    steps.remove(index);
                    return true;
                }
                let step = &mut steps[index];
                if let Some(TaskStatusChange::Set(status)) = update.status {
                    step.status = status;
                }
                if let Some(subject) = update.subject {
                    step.content = subject;
                }
                if let Some(form) = update.active_form {
                    step.active_form = Some(form);
                }
                true
            }
            PendingTask::Update(_) => false,
        }
    }

    pub(super) fn payload(&self, secrets: &[String]) -> Value {
        let payload = if let Some(todos) = &self.todos {
            json!({"todos":todos})
        } else {
            json!({"source":"exit_plan_mode","plan":self.plan})
        };
        redact_json_value(&payload, secrets, MAX_BLOCK_TEXT_BYTES)
    }

    pub(super) fn completed(&self) -> bool {
        self.todos
            .as_ref()
            .is_some_and(|steps| steps.iter().all(|step| step.status == Status::Completed))
    }
}
