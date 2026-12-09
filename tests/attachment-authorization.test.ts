import { expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import BaiShouSettings from "../src/components/BaiShouSettings";
import { ChatHistoryAuthorization } from "../src/components/MemorySettings";

it("offers current-agent historical attachment authorization in default memory settings", () => {
  const html = renderToStaticMarkup(createElement(BaiShouSettings));
  expect(html).toContain("历史附件授权");
  expect(html).toContain("30 天");
  expect(html).toContain("当前人物");
  expect(html).toContain("本轮附件不受此授权影响");
  expect(html).not.toContain("整理模型");
  expect(html).not.toContain("回答模型</label>");
});

it("limits the authorization component to the current Agent's historical attachments", () => {
  const html = renderToStaticMarkup(createElement(ChatHistoryAuthorization, { botId: "a" }));
  expect(html).toContain("历史附件授权");
  expect(html).toContain("历史附件及其派生上下文");
  expect(html).toContain("允许当前 Agent 使用历史附件");
  expect(html).not.toContain("回答模型");
});
