// Local synthetic SSE fixture. Never forwards requests to an external service.
import http from "node:http";
import fs from "node:fs";
fs.mkdirSync(".local", { recursive: true });
const server = http.createServer(async (req, res) => {
  if (req.method !== "POST" || req.url !== "/v1/chat/completions") {
    res.writeHead(404).end();
    return;
  }
  let raw = "";
  for await (const chunk of req) raw += chunk;
  let body;
  try {
    body = JSON.parse(raw);
  } catch {
    res.writeHead(400).end();
    return;
  }
  const last = body.messages?.at(-1)?.content ?? "";
  const meta = {
    model: body.model,
    count: body.messages?.length,
    roles: body.messages?.map((m) => m.role),
    closed: false,
  };
  if (last.includes("401")) {
    res
      .writeHead(401, { "Content-Type": "application/json" })
      .end(JSON.stringify({ error: { message: "Synthetic unauthorized" } }));
    return;
  }
  res.writeHead(200, {
    "Content-Type": "text/event-stream",
    "Cache-Control": "no-cache",
    Connection: "close",
  });
  const remembered = body.messages?.some(
    (m) => m.role === "user" && m.content.includes("42"),
  );
  const text = last.includes("慢")
    ? "这是用于停止生成验收的模拟长回复。".repeat(200)
    : body.messages?.filter((m) => m.role === "user").length > 1
      ? `你在这段对话里给出的数字是 **${remembered ? "42" : "未指定"}**。\n\n这是本机模拟服务的多轮上下文检查，未调用真实模型。`
      : '你好，欢迎来到 hino。\n\n本会话的数字是 **42**。这是本机模拟回复，用来检查文字流式、排版与上下文。\n\n### 从一个想法开始\n\n- 保留每一段对话\n- 按你的节奏阅读\n- 随时停止生成\n\n```python\ndef hello():\n    return "你好，hino"\n\nprint(hello())\n```\n\n后续可用你的真实 API 配置进行联调。';
  let index = 0;
  const timer = setInterval(
    () => {
      if (index >= text.length) {
        res.write(
          "data: " +
            JSON.stringify({
              choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
            }) +
            "\r\n\r\n",
        );
        res.end("data: [DONE]\r\n\r\n");
        clearInterval(timer);
        return;
      }
      const delta = text.slice(index, index + 5);
      index += 5;
      res.write(
        "data: " +
          JSON.stringify({
            choices: [
              { index: 0, delta: { content: delta }, finish_reason: null },
            ],
          }) +
          "\r\n\r\n",
      );
    },
    last.includes("慢") ? 100 : 28,
  );
  res.on("close", () => {
    clearInterval(timer);
    meta.closed = true;
    meta.generatedCharacters = index;
    fs.appendFileSync(".local/mock-events.jsonl", JSON.stringify(meta) + "\n");
  });
});
server.listen(18741, "127.0.0.1", () =>
  console.log("Synthetic Chat Completions fixture: http://127.0.0.1:18741/v1"),
);
