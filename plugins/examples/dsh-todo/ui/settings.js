const form = document.getElementById("task-form");
const title = document.getElementById("title");
const status = document.getElementById("status");
const priority = document.getElementById("priority");
const notice = document.getElementById("notice");
const tasks = document.getElementById("tasks");
const submit = document.getElementById("submit");
const cancel = document.getElementById("cancel");
const reload = document.getElementById("reload");
let revision;
let selectedId;
let busy = false;

function render(list) {
  revision = list.revision;
  tasks.replaceChildren();
  for (const item of list.items) {
    const row = document.createElement("li");
    const text = document.createElement("span");
    const statusLabel = [...status.options].find((option) => option.value === item.status).textContent;
    text.textContent = `${item.title} · ${statusLabel} · ${item.priority.toUpperCase()}`;
    const edit = document.createElement("button");
    edit.textContent = "编辑";
    edit.addEventListener("click", () => {
      selectedId = item.id;
      title.value = item.title;
      status.value = item.status;
      priority.value = item.priority;
      submit.textContent = "保存待办";
      cancel.hidden = false;
      title.focus();
    });
    const remove = document.createElement("button");
    remove.textContent = "删除";
    remove.addEventListener("click", () => {
      void call("todos.delete", { id: item.id, revision }, "已删除。");
    });
    row.append(text, edit, remove);
    tasks.append(row);
  }
}

async function call(method, params, message) {
  if (busy) return;
  busy = true;
  submit.disabled = true;
  reload.disabled = true;
  tasks.inert = true;
  try {
    const list = await window.hino.request("server.call", { method, params });
    form.reset();
    render(list);
    notice.textContent = message ?? (list.items.length ? "" : "还没有待办。");
  } catch (error) {
    notice.textContent = error.message;
  } finally {
    busy = false;
    submit.disabled = revision === undefined;
    reload.disabled = false;
    tasks.inert = false;
  }
}

form.addEventListener("reset", () => {
  selectedId = undefined;
  submit.textContent = "添加待办";
  cancel.hidden = true;
});
function saveTask() {
  if (!submit.disabled && form.reportValidity()) {
    void call("todos.save", { id: selectedId, title: title.value, status: status.value, priority: priority.value, revision }, "已保存。");
  }
}

submit.addEventListener("click", saveTask);
title.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.isComposing) {
    event.preventDefault();
    saveTask();
  }
});
reload.addEventListener("click", () => void call("todos.list"));
window.hino.on(({ type }) => { if (type === "init") void call("todos.list"); });
window.hino.ready();
