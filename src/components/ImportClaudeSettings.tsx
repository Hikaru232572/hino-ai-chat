import { useState } from "react";
import { Download, FolderSearch, RefreshCw } from "lucide-react";
import { bridge, desktop } from "../bridge";
import type { ImportPreview, ImportReport } from "../types";

export default function ImportClaudeSettings() {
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
      if (!desktop) throw new Error("请在桌面应用中导入本机 Claude Code 配置。");
      const result = await bridge.previewClaudeImport(source.trim() || null);
      setPreview(result);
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

  return (
    <div className="provider-form">
      <div className="form-heading">
        <h3>导入本机 Claude Code</h3>
        <span>只读复制 · 单向</span>
      </div>
      <label>
        源目录{" "}
        <span className="optional">留空使用 %USERPROFILE%\.claude</span>
        <input
          value={source}
          onChange={(e) => {
            setSource(e.target.value);
            setPreview(null);
            setReport(null);
          }}
          placeholder="C:\Users\你\.claude"
          autoCapitalize="off"
          spellCheck={false}
        />
      </label>
      <p className="field-hint">
        只读取你选择的目录，不写回源目录，也不读取凭证、聊天转录或缓存。每次导入前
        先扫描预览，确认分类与冲突后再复制到 Hino 的隔离配置根。
      </p>
      <div className="import-actions">
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={() => void scan()}
        >
          <FolderSearch size={14} />
          扫描预览
        </button>
        {preview && (
          <span className="field-hint import-summary">
            {total} 个条目 · 源 {preview.sourceRoot}
          </span>
        )}
      </div>

      {preview && (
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
      )}

      {preview && (
        <div className="import-options">
          <label className="inline-check">
            <input
              type="checkbox"
              checked={overwrite}
              onChange={(e) => {
                setOverwrite(e.target.checked);
                setOverwriteConfirmed(false);
              }}
            />
            覆盖 Hino 配置根中的同名目标
          </label>
          {overwrite && (
            <label className="inline-check warning">
              <input
                type="checkbox"
                checked={overwriteConfirmed}
                onChange={(e) => setOverwriteConfirmed(e.target.checked)}
              />
              我确认覆盖，此操作不会自动备份
            </label>
          )}
        </div>
      )}

      {preview?.skipped.length ? (
        <details className="import-skipped">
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
        <div className="import-report" role="status">
          <strong>已写入 Hino 配置根</strong>
          <p>
            {report.imported.length} 个条目已完成；Skills {report.written.skills} ·
            Agents {report.written.agents} · Commands {report.written.commands} ·
            Plugins {report.written.plugins} · rules {report.written.rules} ·
            Hooks {report.written.hooks} · MCP {report.written.mcp}
            {report.written.claudeMd ? " · CLAUDE.md" : ""}
          </p>
          <p className="field-hint">
            导入只完成文件写入；实际 CLI 加载在下一回合生效，本次导入未调用模型验证。
          </p>
          {report.skipped.length > 0 && (
            <details>
              <summary>导入时未覆盖/跳过 {report.skipped.length} 项</summary>
              <ul>
                {report.skipped.map((item) => (
                  <li key={`${item.path}-${item.reason}`}>
                    <code>{item.path}</code>
                    <span>{item.reason}</span>
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <footer className="form-footer">
        <button
          type="button"
          className="text-button"
          disabled={busy}
          onClick={() => void scan()}
        >
          <RefreshCw size={14} />
          重新扫描
        </button>
        <button
          className="primary-button"
          type="button"
          disabled={busy || !preview}
          onClick={() => void run()}
        >
          <Download size={14} />
          {busy ? "导入中…" : "开始导入"}
        </button>
      </footer>
    </div>
  );
}
