import { useEffect, useState } from "react";
import { bridge, desktop } from "../bridge";
import type { BudgetDefaults, ModelProfile } from "../types";

const sourceLabel = (source: string) => {
  switch (source) {
    case "manual":
      return "手动覆盖";
    case "provider":
      return "服务商元数据";
    case "spec":
      return "内置规格表";
    default:
      return "保守回退";
  }
};

export default function ModelBudget({
  model,
  name,
}: {
  model: string;
  name: string;
}) {
  const [profile, setProfile] = useState<ModelProfile>();
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    if (desktop)
      void bridge
        .chatProfile(model)
        .then((p) => {
          if (live) setProfile(p);
        })
        .catch((e) => {
          if (live) setMessage(String(e));
        });
    return () => {
      live = false;
    };
  }, [model]);
  return (
    <details className="model-budget">
      <summary>{name} · 可选上下文预算</summary>
      <p className="field-hint">
        窗口优先使用你的手动覆盖，其次服务商元数据、内置规格表，最后是可配置的保守回退。
        留空窗口时自动识别，不会把自动结果写成手动值；估算按 Token 形状并保留误差余量。
      </p>
      {profile && (
        <>
          <p className="field-hint">
            当前生效窗口：{profile.window ?? "未知"} tokens（
            {sourceLabel(profile.window_source)}） · 输出预算另计 · 估算误差余量{" "}
            {profile.error_margin_percent}%
          </p>
          <fieldset disabled={busy}>
            {(
              [
                ["manual_window", "手动上下文窗口（留空自动识别）"],
                ["input_limit", "服务商输入限制"],
                ["output_limit", "输出预算（默认 2048）"],
              ] as const
            ).map(([key, label]) => (
              <label key={key}>
                {label}
                <input
                  type="number"
                  min="1"
                  max="2000000000"
                  value={profile[key] ?? ""}
                  onChange={(e) =>
                    setProfile({
                      ...profile,
                      [key]: e.target.value ? Number(e.target.value) : null,
                    })
                  }
                />
              </label>
            ))}
            <label>
              已验证的输出参数
              <select
                value={profile.output_parameter ?? ""}
                onChange={(e) =>
                  setProfile({
                    ...profile,
                    output_parameter: (e.target.value ||
                      null) as ModelProfile["output_parameter"],
                  })
                }
              >
                <option value="">未知 / 不发送额外字段</option>
                <option value="max_tokens">已确认支持 max_tokens</option>
                <option value="max_completion_tokens">
                  已确认支持 max_completion_tokens
                </option>
              </select>
            </label>
            <button
              type="button"
              onClick={() => {
                setBusy(true);
                setMessage("");
                void bridge
                  .saveChatProfile(model, profile)
                  .then(() => bridge.chatProfile(model))
                  .then((p) => {
                    setProfile(p);
                    setMessage("预算已保存；不会自动重新发送聊天。");
                  })
                  .catch((e) => setMessage(String(e)))
                  .finally(() => setBusy(false));
              }}
            >
              保存此模型预算
            </button>
            <button
              type="button"
              onClick={() => {
                setBusy(true);
                setMessage("");
                void bridge
                  .refreshModelMetadata(model)
                  .then((window) =>
                    bridge.chatProfile(model).then((p) => {
                      setProfile(p);
                      setMessage(
                        window
                          ? `已从服务商读取窗口：${window} tokens。手动覆盖仍然优先。`
                          : "服务商未返回可识别的窗口元数据；现有来源保持不变。",
                      );
                    }),
                  )
                  .catch((e) => setMessage(String(e)))
                  .finally(() => setBusy(false));
              }}
            >
              从服务商读取窗口
            </button>
          </fieldset>
        </>
      )}
      {message && <p role="status">{message}</p>}
    </details>
  );
}

export function BudgetDefaultsPanel() {
  const [defaults, setDefaults] = useState<BudgetDefaults>();
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (desktop)
      void bridge
        .budgetDefaults()
        .then(setDefaults)
        .catch((e) => setMessage(String(e)));
  }, []);
  if (!defaults) return null;
  return (
    <details className="model-budget">
      <summary>未知模型与估算余量默认值（全局）</summary>
      <fieldset disabled={busy}>
        <label>
          未知模型回退窗口
          <input
            type="number"
            min="1024"
            max="2000000000"
            value={defaults.unknownWindow}
            onChange={(e) =>
              setDefaults({ ...defaults, unknownWindow: Number(e.target.value) })
            }
          />
        </label>
        <label>
          Agent 框架/工具定义预留
          <input
            type="number"
            min="0"
            max="1000000"
            value={defaults.frameworkOverhead}
            onChange={(e) =>
              setDefaults({
                ...defaults,
                frameworkOverhead: Number(e.target.value),
              })
            }
          />
        </label>
        <label>
          估算误差余量（%）
          <input
            type="number"
            min="0"
            max="50"
            value={defaults.errorMarginPercent}
            onChange={(e) =>
              setDefaults({
                ...defaults,
                errorMarginPercent: Number(e.target.value),
              })
            }
          />
        </label>
        <button
          type="button"
          onClick={() => {
            setBusy(true);
            setMessage("");
            void bridge
              .saveBudgetDefaults(defaults)
              .then(() => setMessage("默认值已保存；不会自动重新发送聊天。"))
              .catch((e) => setMessage(String(e)))
              .finally(() => setBusy(false));
          }}
        >
          保存默认值
        </button>
      </fieldset>
      {message && <p role="status">{message}</p>}
    </details>
  );
}
