import { randomUUID } from "node:crypto";
import { createInterface } from "node:readline";
import { openDb, readList, writeList } from "./upstream/db.mjs";
import { DEFAULT_PRIORITY, DEFAULT_STATUS, MAX_ITEMS, MAX_TEXT, PRIORITIES, STATUSES } from "./upstream/types.mjs";

let db;

function change({ revision, id }, update) {
  const current = readList(db);
  if (current.revision !== revision) {
    throw new Error("待办已在另一处修改。请重新读取列表。");
  }
  const items = current.items;
  const index = items.findIndex((item) => item.id === id);
  if (id !== undefined && index < 0) throw new Error("这条待办已不存在。");
  update(items, index);
  writeList(db, items, current.revision + 1);
  return readList(db);
}

const methods = new Map(Object.entries({
  initialize({ dataDir }) {
    db = openDb(dataDir);
    return { ok: true };
  },
  "config.changed"() {
    return { ok: true };
  },
  "todos.list"() {
    return readList(db);
  },
  "todos.save"(params) {
    const { id, status = DEFAULT_STATUS, priority = DEFAULT_PRIORITY } = params;
    const title = typeof params.title === "string" ? params.title.trim() : "";
    if (!title || title.length > MAX_TEXT || !STATUSES.includes(status) || !PRIORITIES.includes(priority)) {
      throw new Error("标题、状态或优先级无效。");
    }
    return change(params, (items, index) => {
      const now = Date.now();
      const old = items[index];
      const completedAt = status === "done" ? old?.completedAt ?? now : undefined;
      if (id === undefined) {
        if (items.length >= MAX_ITEMS) throw new Error("待办清单已达到上限。");
        items.push({ id: randomUUID(), title, status, priority, createdAt: now, completedAt });
      } else {
        items[index] = { ...old, title, status, priority, completedAt };
      }
    });
  },
  "todos.delete"(params) {
    if (typeof params.id !== "string") throw new Error("缺少待办 ID。");
    return change(params, (items, index) => items.splice(index, 1));
  },
  shutdown() {
    db?.close();
    process.exit(0);
  },
}));

const lines = createInterface({ input: process.stdin });
for await (const line of lines) {
  let request;
  try {
    request = JSON.parse(line);
    const method = methods.get(request.method);
    if (!method) throw new Error("未知后台方法。");
    const result = method(request.params ?? {});
    if (request.id !== undefined) {
      console.log(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }));
    }
  } catch (error) {
    if (request?.id === undefined) {
      console.error(error.message);
    } else {
      console.log(JSON.stringify({ jsonrpc: "2.0", id: request.id, error: { code: -32000, message: error.message } }));
    }
  }
}
db?.close();
