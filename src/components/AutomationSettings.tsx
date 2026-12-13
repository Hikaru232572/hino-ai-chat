import { useCallback, useEffect, useRef, useState } from "react";
import { bridge, desktop } from "../bridge";
import { t } from "../i18n/messages";
import { useChat } from "../state/chat";
import { useLocale, type AppLocale } from "../state/locale";
import type { AgentModel, AutomationRun, AutomationSchedule, Bot, BotAutomation, BotAutomationInput } from "../types";

const schedules: AutomationSchedule[] = ["once", "interval", "daily"];
const blank = (botId: string): BotAutomationInput => ({
  botId, name: "", prompt: "", scheduleKind: "once", scheduleValue: "", enabled: true,
});
const scheduleKeys = { once: "auto.once", interval: "auto.interval", daily: "auto.daily" } as const;
const valueKeys = { once: "auto.onceValue", interval: "auto.intervalValue", daily: "auto.dailyValue" } as const;
const statusKeys = {
  idle: "auto.idle", running: "auto.running", complete: "auto.complete",
  failed: "auto.failed", stopped: "auto.stopped",
} as const;

function localTime(value: string, locale: AppLocale) {
  return new Date(value).toLocaleString(locale, { dateStyle: "short", timeStyle: "short" });
}

function scheduleText(entry: BotAutomation, locale: AppLocale) {
  if (entry.scheduleKind === "once") return localTime(entry.scheduleValue, locale);
  return t(locale, entry.scheduleKind === "daily" ? "auto.at" : "auto.every", { value: entry.scheduleValue });
}

export function AutomationCard({
  entry, botName, locale, runs, pending, confirm, onEdit, onToggle, onRun, onOpen, onDelete, onCancelDelete, onHistory,
}: {
  entry: BotAutomation;
  botName: string;
  locale: AppLocale;
  runs?: AutomationRun[];
  pending: boolean;
  confirm: boolean;
  onEdit: () => void;
  onToggle: () => void;
  onRun: () => void;
  onOpen: (id: string) => void;
  onDelete: () => void;
  onCancelDelete: () => void;
  onHistory: (show: boolean) => void;
}) {
  const busy = pending || entry.lastStatus === "running";
  return (
    <article className="v2-form-card v2-automation-card">
      <header>
        <strong>{entry.name}</strong>
        <label className="v2-automation-toggle">
          <input type="checkbox" role="switch" checked={entry.enabled} disabled={pending}
            onChange={onToggle} aria-label={entry.name + " " + t(locale, "auto.enabled")} />
          {t(locale, entry.enabled ? "auto.enabled" : "auto.disabled")}
        </label>
      </header>
      <p>{botName} · {t(locale, scheduleKeys[entry.scheduleKind])} · {scheduleText(entry, locale)}</p>
      <p className="v2-field-hint">
        {t(locale, statusKeys[entry.lastStatus])}
        {entry.lastRunAt && <> · {t(locale, "auto.last", { time: localTime(entry.lastRunAt, locale) })}</>}
        {entry.nextRunAt && <> · {t(locale, "auto.next", { time: localTime(entry.nextRunAt, locale) })}</>}
      </p>
      {entry.lastError && <p className="form-error" role="alert">{entry.lastError}</p>}
      <div className="v2-automation-actions">
        <button type="button" className="v2-btn-primary" disabled={busy} onClick={onRun}>{t(locale, "auto.runNow")}</button>
        {entry.lastConversationId && <button type="button" className="v2-btn-ghost"
          onClick={() => entry.lastConversationId && onOpen(entry.lastConversationId)}>{t(locale, "auto.openRun")}</button>}
        <button type="button" className="v2-btn-ghost" disabled={busy} onClick={onEdit}>{t(locale, "auto.edit")}</button>
        {!confirm && <button type="button" className="v2-btn-danger" disabled={busy} onClick={onDelete}>{t(locale, "auto.delete")}</button>}
      </div>
      {confirm && <div className="v2-automation-actions">
        <span>{t(locale, "auto.deletePrompt")}</span>
        <button type="button" className="v2-btn-ghost" onClick={onCancelDelete}>{t(locale, "auto.cancel")}</button>
        <button type="button" className="v2-btn-danger" disabled={busy} onClick={onDelete}>{t(locale, "auto.confirmDelete")}</button>
      </div>}
      <details onToggle={(event) => onHistory(event.currentTarget.open)}>
        <summary>{t(locale, "auto.runs")}</summary>
        {runs?.length === 0 && <p className="v2-field-hint">{t(locale, "auto.noRuns")}</p>}
        {runs?.map((run) => <div key={run.id} className="v2-automation-run">
          <p>{localTime(run.startedAt, locale)} · {t(locale, statusKeys[run.status])}</p>
          {run.summaryText && <p>{run.summaryText}</p>}
          {run.error && <p className="form-error">{run.error}</p>}
          {run.conversationId && <button type="button" className="text-button"
            onClick={() => run.conversationId && onOpen(run.conversationId)}>{t(locale, "auto.openRun")}</button>}
        </div>)}
      </details>
    </article>
  );
}

function AutomationForm({ locale, bots, models, input, pending, onChange, onSave, onCancel }: {
  locale: AppLocale;
  bots: Bot[];
  models: AgentModel[];
  input: BotAutomationInput;
  pending: boolean;
  onChange: (value: BotAutomationInput) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const update = (value: Partial<BotAutomationInput>) => onChange({ ...input, ...value });
  return <form className="v2-form-card v2-automation-form" onSubmit={(event) => { event.preventDefault(); onSave(); }}>
    <fieldset disabled={pending}>
      <label className="v2-field">{t(locale, "auto.bot")}
        <select value={input.botId} onChange={(event) => update({ botId: event.target.value })}>
          {bots.map((bot) => <option key={bot.id} value={bot.id}>{bot.name}</option>)}
        </select>
      </label>
      <label className="v2-field">{t(locale, "auto.name")}
        <input required maxLength={80} value={input.name} onChange={(event) => update({ name: event.target.value })} />
      </label>
      <label className="v2-field">{t(locale, "auto.prompt")}
        <textarea required rows={4} maxLength={16000} value={input.prompt} onChange={(event) => update({ prompt: event.target.value })} />
      </label>
      <label className="v2-field">{t(locale, "auto.schedule")}
        <select value={input.scheduleKind} onChange={(event) => {
          const kind = event.target.value as AutomationSchedule;
          update({ scheduleKind: kind, scheduleValue: kind === "interval" ? "30" : "" });
        }}>
          {schedules.map((value) => <option key={value} value={value}>{t(locale, scheduleKeys[value])}</option>)}
        </select>
      </label>
      <label className="v2-field">{t(locale, valueKeys[input.scheduleKind])}
        <input required type={input.scheduleKind === "once" ? "datetime-local" : input.scheduleKind === "daily" ? "time" : "number"}
          min={input.scheduleKind === "interval" ? 5 : undefined} max={input.scheduleKind === "interval" ? 10080 : undefined}
          value={input.scheduleValue} onChange={(event) => update({ scheduleValue: event.target.value })} />
      </label>
      <details>
        <summary>{t(locale, "auto.advanced")}</summary>
        <label className="v2-field">{t(locale, "auto.workspace")}
          <input value={input.workspace ?? ""} onChange={(event) => update({ workspace: event.target.value })} />
        </label>
        <label className="v2-field">{t(locale, "auto.model")}
          <select value={input.agentModelId ?? ""} onChange={(event) => update({ agentModelId: event.target.value || null })}>
            <option value="">{t(locale, "auto.defaultModel")}</option>
            {models.map((model) => <option key={model.id} value={model.id}>{model.name}</option>)}
          </select>
        </label>
      </details>
      <div className="v2-automation-actions">
        <button type="submit" className="v2-btn-primary">{t(locale, "auto.save")}</button>
        <button type="button" className="v2-btn-ghost" onClick={onCancel}>{t(locale, "auto.cancel")}</button>
      </div>
    </fieldset>
  </form>;
}

function dateInput(value: string) {
  const date = new Date(value);
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}

export default function AutomationSettings({ onOpen }: { onOpen: (id: string) => Promise<void> }) {
  const locale = useLocale((state) => state.locale);
  const bots = useChat((state) => state.bots);
  const [entries, setEntries] = useState<BotAutomation[]>([]);
  const [models, setModels] = useState<AgentModel[]>([]);
  const [history, setHistory] = useState<Record<string, AutomationRun[]>>({});
  const [form, setForm] = useState<BotAutomationInput | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const opened = useRef(new Set<string>());
  const sequence = useRef(0);

  const load = useCallback(async (changed?: string) => {
    const version = ++sequence.current;
    const entries = await bridge.listAutomations();
    if (version === sequence.current) setEntries(entries);
    if (changed && entries.some((entry) => entry.id === changed) && opened.current.has(changed)) {
      const runs = await bridge.listAutomationRuns(changed);
      if (version === sequence.current) setHistory((state) => ({ ...state, [changed]: runs }));
    }
  }, []);

  useEffect(() => {
    if (!desktop) return;
    let current = true;
    const showError = (error: unknown) => { if (current) setError(String(error)); };
    const listener = bridge.listenAutomations((id) => { if (current) void load(id).catch(showError); });
    void listener.then(() => { if (current) return load(); }).catch(showError);
    void bridge.listAgentModels().then((models) => {
      if (current) setModels(models.filter((model) => model.agentCompatible));
    }).catch(showError);
    return () => {
      current = false;
      sequence.current++;
      void listener.then((unlisten) => unlisten(), showError);
    };
  }, [load]);

  const act = async (action: () => Promise<unknown>, changed?: string) => {
    setBusy(true);
    setError("");
    try {
      await action();
      await load(changed);
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  };

  const save = () => {
    if (!form) return;
    void act(async () => {
      const existing = entries.find((entry) => entry.id === form.id);
      const value = form.scheduleKind === "once" ? new Date(form.scheduleValue) : null;
      if (value && Number.isNaN(value.getTime())) throw new Error(t(locale, "auto.invalidTime"));
      const scheduleValue = value
        ? existing?.scheduleKind === "once" && dateInput(existing.scheduleValue) === form.scheduleValue
          ? existing.scheduleValue
          : value.toISOString()
        : form.scheduleValue;
      await bridge.saveAutomation({ ...form, scheduleValue });
      setForm(null);
    }, form.id);
  };

  return <section className="v2-settings-pane v2-automation">
    <div className="v2-pane-header v2-automation-heading">
      <h3 className="v2-pane-title">{t(locale, "auto.title")}</h3>
      <button className="v2-btn-primary" type="button" disabled={busy || !desktop || !bots.length}
        onClick={() => setForm(blank(bots[0].id))}>{t(locale, "auto.new")}</button>
    </div>
    {error && <p className="form-error" role="alert">{error}</p>}
    {form && <AutomationForm locale={locale} bots={bots} models={models} input={form} pending={busy}
      onChange={setForm} onSave={save} onCancel={() => setForm(null)} />}
    {!entries.length && !form && <p className="v2-field-hint">{t(locale, "auto.empty")}</p>}
    {entries.map((entry) => <AutomationCard key={entry.id} entry={entry} locale={locale}
      botName={bots.find((bot) => bot.id === entry.botId)?.name ?? entry.botId}
      runs={history[entry.id]} confirm={confirm === entry.id} pending={busy}
      onToggle={() => void act(() => bridge.toggleAutomation(entry.id, !entry.enabled), entry.id)}
      onEdit={() => setForm({ ...entry, scheduleValue: entry.scheduleKind === "once" ? dateInput(entry.scheduleValue) : entry.scheduleValue })}
      onRun={() => void act(() => bridge.runAutomationNow(entry.id), entry.id)}
      onOpen={(id) => void onOpen(id).catch((error) => setError(String(error)))}
      onCancelDelete={() => setConfirm(null)}
      onHistory={(show) => {
        if (show) {
          opened.current.add(entry.id);
          void bridge.listAutomationRuns(entry.id)
            .then((runs) => setHistory((state) => ({ ...state, [entry.id]: runs })))
            .catch((error) => setError(String(error)));
        } else opened.current.delete(entry.id);
      }}
      onDelete={() => {
        if (confirm !== entry.id) setConfirm(entry.id);
        else void act(async () => { await bridge.deleteAutomation(entry.id); setConfirm(null); });
      }} />)}
  </section>;
}
