
import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { t, type MessageKey } from "../i18n/messages";
import { useLocale } from "../state/locale";
import type { McpPolicy, McpServer, McpServerInput } from "../types";

type Field = "name" | "slug" | "command" | "cwd" | "url";
const policies = ["allow", "ask", "deny"] as const;
const blank = (): McpServerInput => ({
  slug: "", name: "", transport: "stdio", enabled: true,
  command: "", args: [], cwd: "", url: "",
});

function draft(server: McpServer): McpServerInput {
  const { id, slug, name, transport, enabled, command, args, cwd, url } = server;
  return { id, slug, name, transport, enabled, command, args, cwd, url };
}

export default function McpSettings() {
  const locale = useLocale((state) => state.locale);
  const copy = (key: MessageKey) => t(locale, key);
  const [servers, setServers] = useState<McpServer[]>([]);
  const [input, setInput] = useState<McpServerInput | null>(null);
  const [args, setArgs] = useState("[]");
  const [key, setKey] = useState("");
  const [secret, setSecret] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const selected = servers.find((server) => server.id === input?.id);
  const stdio = input?.transport === "stdio";

  function select(server?: McpServer) {
    setInput(server ? draft(server) : blank());
    setArgs(JSON.stringify(server?.args ?? []));
    setKey("");
    setSecret("");
    setConfirmDelete(false);
    setSaved(false);
    setError("");
  }

  useEffect(() => {
    if (!desktop) { setBusy(false); return; }
    let active = true;
    bridge.listMcpServers().then((items) => {
      if (!active) return;
      setServers(items);
      if (items[0]) select(items[0]);
    }, (error) => {
      if (active) setError(String(error));
    }).finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, []);

  function update(next: Partial<McpServerInput>) {
    setSaved(false);
    setInput((current) => current && { ...current, ...next });
  }

  function put(server: McpServer) {
    setServers((items) => items.some((item) => item.id === server.id)
      ? items.map((item) => item.id === server.id ? server : item)
      : [...items, server]);
  }

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setSaved(false);
    setError("");
    try {
      await action();
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  }

  async function save(test: boolean) {
    if (!input) return;
    await run(async () => {
      const parsed: unknown = stdio ? JSON.parse(args) : [];
      if (!Array.isArray(parsed) || !parsed.every((arg) => typeof arg === "string")) {
        throw new Error(copy("extensions.args"));
      }
      const pending = key.trim() && secret ? newSecret(input) : {};
      const entry = await bridge.saveMcpServer({ ...input, ...pending, args: parsed });
      put(entry);
      select(entry);
      setSaved(true);
      if (test) {
        const report = await bridge.testMcpServer(entry.id);
        put({
          ...entry, lastStatus: report.status, lastError: report.error, lastTestedAt: report.testedAt,
          cachedTools: report.status === "ok" ? report.tools : entry.cachedTools,
        });
      }
    });
  }

  function field(name: Field, label: MessageKey, placeholder?: string) {
    return (
      <label className="v2-field">
        <span>{copy(label)}</span>
        <input value={input?.[name] ?? ""} onChange={(event) => update({ [name]: event.target.value })}
          placeholder={placeholder} className={name === "name" ? undefined : "v2-mono-input"}
          spellCheck={false} required={name !== "cwd"} />
      </label>
    );
  }

  function newSecret(current: McpServerInput) {
    return stdio
      ? { setEnv: { ...current.setEnv, [key.trim()]: secret } }
      : { setHeaders: { ...current.setHeaders, [key.trim().toLowerCase()]: secret } };
  }

  const pending = stdio ? input?.setEnv : input?.setHeaders;
  const removed = stdio ? input?.removeEnvKeys : input?.removeHeaderKeys;
  const savedKeys = stdio ? selected?.envKeys : selected?.headerKeys;
  const keys = [...new Set([...(savedKeys ?? []).filter((name) => !removed?.includes(name)), ...Object.keys(pending ?? {})])];
  function removeSecret(name: string) {
    const remaining = Object.fromEntries(Object.entries(pending ?? {}).filter(([key]) => key !== name));
    update(stdio
      ? { setEnv: remaining, removeEnvKeys: [...removed ?? [], name] }
      : { setHeaders: remaining, removeHeaderKeys: [...removed ?? [], name] });
  }

  function policy(tool: string, label: string, description?: string) {
    if (!selected) return null;
    return (
      <label className="v2-field v2-extension-row" key={tool}>
        <span><strong>{label}</strong>{description && <small>{description}</small>}</span>
        <select value={selected.toolPolicies[tool] ?? (tool === "*" ? "ask" : "")}
          onChange={(event) => {
            const value = event.target.value as McpPolicy | "";
            void run(async () => {
              put(await bridge.setMcpToolPolicy(selected.id, tool, value || null));
              setSaved(true);
            });
          }}>
          {tool !== "*" && <option value="">{copy("extensions.inherit")}</option>}
          {policies.map((policy) => <option key={policy} value={policy}>{copy(`extensions.${policy}`)}</option>)}
        </select>
      </label>
    );
  }

  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <h3 className="prompt-serif v2-pane-title">{copy("settings.navMcp")}</h3>
      </div>
      {!desktop ? <p>{copy("extensions.desktop")}</p> : <>
        <div className="v2-extension-actions" aria-label={copy("settings.navMcp")}>
          {servers.map((server) => (
            <div className="v2-extension-chip" key={server.id}>
              <button type="button" className={`v2-model-chip ${selected?.id === server.id ? "is-selected" : ""}`}
                disabled={busy} aria-pressed={selected?.id === server.id} onClick={() => select(server)}>
                <span className={`v2-extension-dot ${server.enabled ? server.lastStatus : ""}`}
                  title={copy(`extensions.${server.lastStatus}`)} />
                {server.name}
              </button>
              <input type="checkbox" checked={server.enabled} disabled={busy}
                aria-label={`${server.name} · ${copy("extensions.on")}`}
                onChange={(event) => {
                  const enabled = event.target.checked;
                  void run(async () => {
                    const next = await bridge.saveMcpServer({ ...draft(server), enabled });
                    put(next);
                    if (selected?.id === server.id) update({ enabled });
                    setSaved(true);
                  });
                }} />
            </div>
          ))}
          <button type="button" className="v2-btn-ghost" disabled={busy} onClick={() => select()}>
            <Plus size={14} />{copy("extensions.addMcp")}
          </button>
        </div>
        {!input && !busy && <p>{copy("extensions.noMcp")}</p>}
        {input && (
          <form className="v2-form-card" onSubmit={(event) => { event.preventDefault(); void save(false); }}>
            <fieldset className="v2-extension-form" disabled={busy}>
              <div className="v2-extension-grid">
                {field("name", "extensions.name")}
                {field("slug", "extensions.slug")}
                <label className="v2-field"><span>{copy("extensions.transport")}</span>
                  <select value={input.transport} onChange={(event) => update({ transport: event.target.value as McpServerInput["transport"] })}>
                    <option value="stdio">stdio</option><option value="http">{selected?.legacySse ? "HTTP (SSE)" : "HTTP"}</option>
                  </select>
                </label>
                <label className="v2-approval-remember">
                  <input type="checkbox" checked={input.enabled} onChange={(event) => update({ enabled: event.target.checked })} />
                  {copy("extensions.on")}
                </label>
              </div>
              {stdio ? <>
                {field("command", "extensions.command")}
                <label className="v2-field"><span>{copy("extensions.args")} · JSON</span>
                  <textarea className="v2-mono-input" rows={2} spellCheck={false} value={args}
                    onChange={(event) => { setSaved(false); setArgs(event.target.value); }} />
                </label>
                {field("cwd", "extensions.cwd", copy("extensions.defaultCwd"))}
              </> : field("url", "extensions.url")}
              <details className="v2-extension-details">
                <summary>{copy(stdio ? "extensions.env" : "extensions.headers")}</summary>
                {keys.map((name) => (
                  <div className="v2-extension-row" key={name}>
                    <code>{name}</code>
                    {savedKeys?.includes(name) && !Object.hasOwn(pending ?? {}, name) && <span className="v2-mini-tag">{copy("extensions.encrypted")}</span>}
                    <button type="button" className="v2-btn-ghost" aria-label={`${copy("extensions.delete")} ${name}`} onClick={() => removeSecret(name)}><Trash2 size={14} /></button>
                  </div>
                ))}
                <div className="v2-extension-grid">
                  <label className="v2-field"><span>{copy("extensions.key")}</span>
                    <input spellCheck={false} value={key} onChange={(event) => setKey(event.target.value)} />
                  </label>
                  <label className="v2-field"><span>{copy("extensions.value")}</span>
                    <input type="password" autoComplete="new-password" value={secret} onChange={(event) => setSecret(event.target.value)} />
                  </label>
                </div>
                <button type="button" className="v2-btn-ghost" disabled={!key.trim() || !secret}
                  onClick={() => { update(newSecret(input)); setKey(""); setSecret(""); }}>
                  <Plus size={14} />{copy("extensions.addKey")}
                </button>
              </details>
              <div className="v2-extension-actions">
                <button type="submit" className="v2-btn-ghost">{copy("extensions.save")}</button>
                <button type="button" className="v2-pill-cta" disabled={!input.name.trim() || !input.slug.trim()}
                  onClick={() => void save(true)}>{copy("extensions.test")}</button>
                {selected && <button className="v2-btn-ghost" type="button" onClick={() => {
                  if (!confirmDelete) { setConfirmDelete(true); return; }
                  void run(async () => {
                    await bridge.deleteMcpServer(selected.id);
                    const remaining = servers.filter(({ id }) => id !== selected.id);
                    setServers(remaining);
                    if (remaining[0]) select(remaining[0]);
                    else { setInput(null); setConfirmDelete(false); }
                  });
                }}>{copy(confirmDelete ? "extensions.confirmDelete" : "extensions.delete")}</button>}
                {confirmDelete && <button className="v2-btn-ghost" type="button" onClick={() => setConfirmDelete(false)}>{copy("extensions.cancel")}</button>}
                {saved && <span role="status">{copy("extensions.saved")}</span>}
              </div>
              {selected && (
                <div className="v2-extension-status" role="status">
                  <span>{copy(`extensions.${selected.lastStatus}`)}</span>
                  {selected.lastTestedAt && <time dateTime={selected.lastTestedAt}>{new Date(selected.lastTestedAt).toLocaleString(locale)}</time>}
                  {selected.lastError && <pre>{selected.lastError}</pre>}
                </div>
              )}
              {selected && (
                <div className="v2-extension-form">
                  <strong>{copy("extensions.policy")}</strong>
                  {policy("*", copy("extensions.defaultPolicy"))}
                  {selected.cachedTools.filter((tool) => tool.name !== "*").map((tool) => policy(tool.name, tool.name, tool.description))}
                </div>
              )}
            </fieldset>
          </form>
        )}
      </>}
      {error && <p className="form-error" role="alert">{error}</p>}
    </section>
  );
}
