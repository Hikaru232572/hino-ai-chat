
import { useEffect, useState } from "react";
import { FolderOpen, Plus } from "lucide-react";
import { bridge, desktop } from "../bridge";
import { t, type MessageKey } from "../i18n/messages";
import { useLocale, type AppLocale } from "../state/locale";
import type { SkillEntry, SkillPreview } from "../types";

export function SkillSourceReview({ preview, locale }: { preview: SkillPreview; locale: AppLocale }) {
  return (
    <div className="v2-extension-form">
      <div className="v2-field">
        <strong>{t(locale, "extensions.source")}</strong>
        <code>{preview.source}</code>
        {preview.source !== preview.sourcePath && <code>{preview.sourcePath}</code>}
      </div>
      <div className="v2-field">
        <strong>{t(locale, "extensions.files", { count: preview.fileCount })}</strong>
        <ul className="v2-skill-files">{preview.files.map((file) => <li key={file}><code>{file}</code></li>)}</ul>
      </div>
      <pre className="v2-skill-source" tabIndex={0} aria-label="SKILL.md">{preview.markdown}</pre>
    </div>
  );
}

export default function SkillsSettings() {
  const locale = useLocale((state) => state.locale);
  const copy = (key: MessageKey) => t(locale, key);
  const [skills, setSkills] = useState<SkillEntry[]>([]);
  const [installing, setInstalling] = useState(false);
  const [source, setSource] = useState("");
  const [review, setReview] = useState<{ preview: SkillPreview; mode: "install" | "read" | "enable" } | null>(null);
  const [overwrite, setOverwrite] = useState(false);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!desktop) { setBusy(false); return; }
    let active = true;
    bridge.listSkills().then((items) => {
      if (active) setSkills(items);
    }, (error) => {
      if (active) setError(String(error));
    }).finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, []);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  }

  function put(skill: SkillEntry) {
    setSkills((items) => [...items.filter((item) => item.id !== skill.id), skill]
      .sort((a, b) => a.name.localeCompare(b.name, locale)));
  }

  function reset(next = "") {
    setSource(next);
    setReview(null);
    setOverwrite(false);
  }

  function install(enable: boolean) {
    if (review?.mode !== "install" || (review.preview.conflict && !overwrite)) return;
    const { sourcePath, reviewToken } = review.preview;
    void run(async () => {
      put(await bridge.installSkill(sourcePath, enable, overwrite, reviewToken));
      setInstalling(false);
      reset();
    });
  }

  return (
    <section className="v2-settings-pane">
      <div className="v2-pane-header">
        <h3 className="prompt-serif v2-pane-title">{copy("settings.navSkills")}</h3>
      </div>
      {!desktop ? <p>{copy("extensions.desktop")}</p> : <>
        <div className="v2-extension-actions">
          <button type="button" className="v2-btn-ghost" disabled={busy || installing}
            onClick={() => { reset(); setInstalling(true); }}>
            <Plus size={14} />{copy("extensions.addSkill")}
          </button>
        </div>
        {installing && (
          <form className="v2-form-card" onSubmit={(event) => {
            event.preventDefault();
            setReview(null);
            setOverwrite(false);
            void run(async () => setReview({ preview: await bridge.previewSkillSource(source.trim()), mode: "install" }));
          }}>
            <fieldset className="v2-extension-form" disabled={busy}>
              <label className="v2-field">
                <span>{copy("extensions.path")}</span>
                <input className="v2-mono-input" spellCheck={false} value={source}
                  onChange={(event) => reset(event.target.value)} required />
              </label>
              <div className="v2-extension-actions">
                <button type="button" className="v2-btn-ghost" onClick={() => void run(async () => {
                  const directory = await bridge.chooseSkillDirectory();
                  if (directory) reset(directory);
                })}><FolderOpen size={14} />{copy("extensions.choose")}</button>
                <button type="submit" className="v2-pill-cta" disabled={!source.trim()}>{copy("extensions.preview")}</button>
                <button type="button" className="v2-btn-ghost" onClick={() => { setInstalling(false); reset(); }}>{copy("extensions.cancel")}</button>
              </div>
            </fieldset>
          </form>
        )}
        {review && (
          <section className="v2-form-card v2-extension-form" aria-label={copy("extensions.preview")}>
            <strong>{review.preview.name}</strong>
            <SkillSourceReview preview={review.preview} locale={locale} />
            {review.mode === "install" && review.preview.conflict && (
              <label className="v2-approval-remember">
                <input type="checkbox" checked={overwrite} onChange={(event) => setOverwrite(event.target.checked)} disabled={busy} />
                {copy("extensions.overwrite")}
              </label>
            )}
            <div className="v2-extension-actions">
              {review.mode === "install" && <>
                <button type="button" className="v2-pill-cta" disabled={busy || review.preview.conflict && !overwrite}
                  onClick={() => install(true)}>{copy("extensions.installOn")}</button>
                <button type="button" className="v2-btn-ghost" disabled={busy || review.preview.conflict && !overwrite}
                  onClick={() => install(false)}>{copy("extensions.installOff")}</button>
              </>}
              {review.mode === "enable" && (
                <button type="button" className="v2-pill-cta" disabled={busy} onClick={() => void run(async () => {
                  put(await bridge.setSkillEnabled(review.preview.id, true, review.preview.reviewToken));
                  setReview(null);
                })}>{copy("extensions.confirmEnable")}</button>
              )}
              <button type="button" className="v2-btn-ghost" disabled={busy} onClick={() => setReview(null)}>{copy("extensions.cancel")}</button>
            </div>
          </section>
        )}
        {!busy && skills.length === 0 && <p>{copy("extensions.noSkills")}</p>}
        {skills.map((skill) => (
          <article className="v2-form-card v2-extension-form" key={skill.id}>
            <div className="v2-extension-row">
              <strong>{skill.name}</strong>
              <label className="v2-approval-remember">
                <input type="checkbox" checked={skill.enabled} disabled={busy} onChange={(event) => {
                  if (event.target.checked) {
                    setInstalling(false);
                    void run(async () => setReview({ preview: await bridge.readInstalledSkill(skill.id), mode: "enable" }));
                  } else {
                    void run(async () => { put(await bridge.setSkillEnabled(skill.id, false)); setReview(null); });
                  }
                }} />
                {copy(skill.enabled ? "extensions.on" : "extensions.off")}
              </label>
            </div>
            {skill.description && <p>{skill.description}</p>}
            <small>{copy("extensions.source")} · <code>{skill.source}</code></small>
            <small>{t(locale, "extensions.files", { count: skill.fileCount })}</small>
            <div className="v2-extension-actions">
              <button type="button" className="v2-btn-ghost" disabled={busy} onClick={() => {
                setInstalling(false);
                void run(async () => setReview({ preview: await bridge.readInstalledSkill(skill.id), mode: "read" }));
              }}>{copy("extensions.read")}</button>
              <button type="button" className="v2-btn-ghost" disabled={busy} onClick={() => {
                if (deleting !== skill.id) { setDeleting(skill.id); return; }
                void run(async () => {
                  await bridge.deleteSkill(skill.id);
                  setSkills((items) => items.filter((item) => item.id !== skill.id));
                  if (review?.preview.id === skill.id) setReview(null);
                  setDeleting(null);
                });
              }}>{copy(deleting === skill.id ? "extensions.confirmDelete" : "extensions.delete")}</button>
              {deleting === skill.id && <button type="button" className="v2-btn-ghost" disabled={busy}
                onClick={() => setDeleting(null)}>{copy("extensions.cancel")}</button>}
            </div>
          </article>
        ))}
      </>}
      {error && <p className="form-error" role="alert">{error}</p>}
    </section>
  );
}
