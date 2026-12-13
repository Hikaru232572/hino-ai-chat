import { useState } from "react";
import { Download, FolderSearch } from "lucide-react";
import { bridge, desktop } from "../bridge";
import type { ImportPreview, ImportReport, SkillPreview } from "../types";
import { SkillSourceReview } from "./SkillsSettings";
import { useLocale } from "../state/locale";
import { t } from "../i18n/messages";

export default function ImportClaudeSettings() {
  const locale = useLocale((state) => state.locale);
  const [skillReviews, setSkillReviews] = useState<Record<string, string>>({});
  const [skillPreview, setSkillPreview] = useState<{ source: string; preview: SkillPreview } | null>(null);
  const [source, setSource] = useState("");
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [selected, setSelected] = useState<Record<string, boolean>>({});
  const [overwrite, setOverwrite] = useState(false);
  const [overwriteConfirmed, setOverwriteConfirmed] = useState(false);
  const [report, setReport] = useState<ImportReport | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const scan = async () => {
    setError("");
    setReport(null);
    setBusy(true);
    try {
      if (!desktop)
        throw new Error("请在桌面应用中导入本机 Claude Code 配置。");
      const result = await bridge.previewClaudeImport(source.trim() || null);
      setPreview(result);
      setSkillReviews({});
      setSkillPreview(null);
      setSelected(
        Object.fromEntries(
          result.categories.map((category) => [
            category.id,
            category.items.length > 0,
          ]),
        ),
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const run = async () => {
    setError("");
    setBusy(true);
    try {
      const categories = Object.entries(selected)
        .filter(([, checked]) => checked)
        .map(([id]) => id);
      if (categories.length === 0) throw new Error("至少选择一个导入分类。");
      if (overwrite && !overwriteConfirmed) {
        throw new Error("请先确认覆盖同名目标。");
      }
      setReport(
        await bridge.importClaudeExtensions(source.trim() || null, {
          categories,
          overwrite,
          skillReviews,
        }),
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const total = preview?.categories.reduce(
    (sum, category) => sum + category.items.length,
    0,
  );

  const skillsToReview = selected.skills
    ? preview?.categories.find((category) => category.id === "skills")?.items ?? []
    : [];

  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <span className="mono-label v2-pane-tag">CLAUDE CODE IMPORT</span>
        <h3 className="prompt-serif v2-pane-title">导入本机 Claude Code 扩展</h3>
        <p className="v2-pane-sub">
          单向只读复制到 Hino 隔离配置根，绝不写回源目录，也不读取凭证、聊天记录或缓存。
        </p>
      </div>

      <div className="v2-form-card">
        <label className="v2-field">
          <span>
            源目录{" "}
            <em className="v2-field-opt">留空默认使用 %USERPROFILE%\.claude</em>
          </span>
          <input
            className="v2-mono-input"
            value={source}
            onChange={(e) => {
              setSource(e.target.value);
              setPreview(null);
              setSkillPreview(null);
              setSkillReviews({});
              setReport(null);
            }}
            placeholder="C:\Users\你\.claude"
            autoCapitalize="off"
            spellCheck={false}
          />
        </label>

        <div className="v2-form-footer">
          <div className="v2-form-footer-left">
            <button
              type="button"
              className="v2-btn-ghost"
              disabled={busy}
              onClick={() => void scan()}
            >
              <FolderSearch size={13.5} />
              <span>{preview ? "重新扫描" : "扫描预览"}</span>
            </button>
            {preview && (
              <span className="v2-mini-tag">
                发现 {total} 项 · {preview.sourceRoot}
              </span>
            )}
          </div>
          {preview && (
            <button
              type="button"
              className="v2-pill-cta"
              disabled={busy || skillsToReview.some((item) => (!item.conflict || overwrite) && !skillReviews[item.source])}
              onClick={() => void run()}
            >
              <Download size={13.5} />
              <span>{busy ? "导入中…" : "开始导入"}</span>
            </button>
          )}
        </div>
      </div>

      {preview && (
        <div className="v2-form-card">
          <div className="import-categories">
            {preview.categories.map((category) => (
              <label
                key={category.id}
                className={`import-category ${category.items.length ? "" : "empty"}`}
              >
                <input
                  type="checkbox"
                  checked={selected[category.id] ?? false}
                  disabled={category.items.length === 0}
                  onChange={(e) =>
                    setSelected((value) => ({
                      ...value,
                      [category.id]: e.target.checked,
                    }))
                  }
                />
                <div>
                  <strong>
                    {category.label}
                    <span>{category.items.length}</span>
                  </strong>
                  <ul>
                    {category.items.slice(0, 8).map((item) => (
                      <li key={`${item.name}-${item.source}`}>
                        {item.name}
                        {item.conflict && <em>已存在</em>}
                      </li>
                    ))}
                    {category.items.length > 8 && (
                      <li>… 另有 {category.items.length - 8} 个</li>
                    )}
                    {category.items.length === 0 && <li>未发现可导入条目</li>}
                  </ul>
                </div>
              </label>
            ))}
          </div>

          {skillsToReview.filter((item) => !item.conflict || overwrite).map((item) => (
            <div className="v2-extension-actions" key={item.source}>
              <button type="button" className="v2-btn-ghost" disabled={busy} onClick={async () => {
                setBusy(true);
                setError("");
                setSkillPreview(null);
                try {
                  setSkillPreview({ source: item.source, preview: await bridge.previewSkillSource(item.source) });
                } catch (error) {
                  setError(String(error));
                } finally {
                  setBusy(false);
                }
              }}>{t(locale, "extensions.read")} · {item.name}</button>
              {skillReviews[item.source] && <span>{t(locale, "extensions.confirmReview")}</span>}
            </div>
          ))}
          {skillPreview && (
            <section className="v2-extension-form" aria-label={t(locale, "extensions.preview")}>
              <SkillSourceReview preview={skillPreview.preview} locale={locale} />
              <button type="button" className="v2-btn-ghost" onClick={() => {
                setSkillReviews((reviews) => ({ ...reviews, [skillPreview.source]: skillPreview.preview.reviewToken }));
                setSkillPreview(null);
              }}>{t(locale, "extensions.confirmReview")}</button>
            </section>
          )}

          <div className="import-options">
            <label className="v2-approval-remember">
              <input
                type="checkbox"
                checked={overwrite}
                onChange={(e) => {
                  setOverwrite(e.target.checked);
                  setOverwriteConfirmed(false);
                }}
              />
              <span>覆盖 Hino 配置根中的同名目标</span>
            </label>
            {overwrite && (
              <label className="v2-approval-remember">
                <input
                  type="checkbox"
                  checked={overwriteConfirmed}
                  onChange={(e) => setOverwriteConfirmed(e.target.checked)}
                />
                <span>我确认覆盖，此操作不会自动备份</span>
              </label>
            )}
          </div>
        </div>
      )}

      {preview?.skipped.length ? (
        <details className="v2-form-card import-skipped">
          <summary>未导入项（{preview.skipped.length}）</summary>
          <ul>
            {preview.skipped.map((item) => (
              <li key={`${item.path}-${item.reason}`}>
                <code>{item.path}</code>
                <span>{item.reason}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}

      {report && (
        <div className="v2-notice-ok" role="status">
          <strong>已写入 Hino 配置根</strong> · 完成 {report.imported.length} 项
          （Skills {report.written.skills} · Agents {report.written.agents} ·
          Commands {report.written.commands} · Plugins {report.written.plugins} ·
          MCP {report.written.mcp}
          {report.written.claudeMd ? " · CLAUDE.md" : ""}），下一回合自动生效。
        </div>
      )}

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
