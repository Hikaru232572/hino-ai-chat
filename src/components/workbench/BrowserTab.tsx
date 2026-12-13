import { useEffect, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Moon, Plus, RefreshCw, X } from "lucide-react";
import { bridge, desktop } from "../../bridge";
import { t } from "../../i18n/messages";
import type { AppLocale } from "../../state/locale";
import type { BrowserFrame, BrowserInputEvent, BrowserViewState } from "../../types";

export const dormantBrowser: BrowserViewState = {
  control: "dormant", activeTab: null, tabs: [], frame: null, takeoverReason: null,
  takeoverRisk: null, agentBusy: false, isolatedProfile: true, filePickerPending: false, notices: [], error: null,
};

type Props = {
  view: BrowserViewState;
  locale: AppLocale;
  onView: (view: BrowserViewState) => void;
};

export default function BrowserTab({ view, locale, onView }: Props) {
  const [frame, setFrame] = useState<BrowserFrame | null>(view.frame);
  const active = view.tabs.find((tab) => tab.id === view.activeTab);
  const [address, setAddress] = useState(active?.url ?? "");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const image = useRef<HTMLImageElement | null>(null);
  const keyboard = useRef<HTMLTextAreaElement | null>(null);
  const composing = useRef(false);
  const lastMove = useRef(0);
  const inputQueue = useRef(Promise.resolve());
  const manual = view.control === "takeover";
  const running = view.control !== "dormant";
  const controls = manual || !view.agentBusy;
  const control = useRef(view.control);
  const inputGeneration = useRef(0);
  if (control.current !== view.control) {
    control.current = view.control;
    inputGeneration.current++;
  }

  useEffect(() => {
    setAddress(active?.url ?? "");
  }, [view.activeTab, active?.url]);

  useEffect(() => {
    if (!desktop || !running) return;
    let mounted = true;
    let received = false;
    const listen = bridge.onBrowserFrame((next) => {
      if (mounted) {
        received = true;
        setFrame(next);
      }
    });
    void listen.then(async () => {
      const current = await bridge.getBrowserState();
      if (mounted && !received) setFrame(current.frame);
    }).catch((failure) => {
      if (mounted) setError(String(failure));
    });
    return () => {
      mounted = false;
      void listen.then((dispose) => dispose(), () => undefined);
    };
  }, [running]);

  useEffect(() => {
    if (manual) keyboard.current?.focus({ preventScroll: true });
    else if (keyboard.current) keyboard.current.value = "";
  }, [manual]);

  async function command(action: () => Promise<BrowserViewState>) {
    setError("");
    setPending(true);
    try {
      onView(await action());
    } catch (failure) {
      setError(String(failure));
    } finally {
      setPending(false);
    }
  }

  function send(event: BrowserInputEvent) {
    const generation = inputGeneration.current;
    inputQueue.current = inputQueue.current.then(async () => {
      if (control.current !== "takeover" || generation !== inputGeneration.current) return;
      try {
        await bridge.browserUserInput(event);
      } catch (failure) {
        setError(String(failure));
      }
    });
  }

  function point(clientX: number, clientY: number) {
    const bounds = image.current?.getBoundingClientRect();
    if (!bounds?.width || !bounds.height) return null;
    const clamp = (coordinate: number) => Math.max(0, Math.min(1, coordinate));
    return { x: clamp((clientX - bounds.left) / bounds.width), y: clamp((clientY - bounds.top) / bounds.height) };
  }

  useEffect(() => {
    const element = image.current;
    if (!manual || !element) return;
    const wheel = (event: WheelEvent) => {
      const position = point(event.clientX, event.clientY);
      if (!position) return;
      event.preventDefault();
      const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? element.clientHeight : 1;
      send({ kind: "wheel", ...position, delta_x: event.deltaX * scale, delta_y: event.deltaY * scale });
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  }, [manual, frame !== null]);

  const diagnostic = error || view.error;
  return (
    <section className="v2-browser" aria-label={t(locale, "browser.tab")}>
      {!running ? (
        <div className="v2-wb-empty v2-browser-dormant">
          <p>{t(locale, "browser.isolated")}</p>
          <button type="button" className="v2-btn-ink" disabled={pending || !desktop}
            onClick={() => void command(() => bridge.startBrowser())}>{t(locale, "browser.start")}</button>
        </div>
      ) : (
        <>
          <div className="v2-browser-tabs" aria-label={t(locale, "browser.tab")}>
            {view.tabs.map((tab) => (
              <div className="v2-browser-tab" key={tab.id}>
                <button type="button" className={tab.id === view.activeTab ? "is-active" : ""}
                  disabled={!controls || pending} aria-pressed={tab.id === view.activeTab} title={tab.title}
                  onClick={() => void command(() => bridge.browserUserTabAction("switch", tab.id))}>
                  {tab.title || t(locale, "browser.untitled")}
                </button>
                <button type="button" className="v2-icon-btn" disabled={!controls || pending}
                  aria-label={t(locale, "browser.close")} title={t(locale, "browser.close")}
                  onClick={() => void command(() => bridge.browserUserTabAction("close", tab.id))}><X size={12} /></button>
              </div>
            ))}
            <button type="button" className="v2-icon-btn" disabled={!controls || pending}
              aria-label={t(locale, "browser.new")} title={t(locale, "browser.new")}
              onClick={() => void command(() => bridge.browserUserTabAction("new"))}><Plus size={14} /></button>
          </div>
          <form className="v2-browser-toolbar" onSubmit={(event) => {
            event.preventDefault();
            if (manual && address.trim()) void command(() => bridge.browserUserNavigate(address.trim()));
          }}>
            {([{ action: "back", Icon: ArrowLeft }, { action: "forward", Icon: ArrowRight }, { action: "reload", Icon: RefreshCw }] as const)
              .map(({ action, Icon }) => (
                <button type="button" className="v2-icon-btn" key={action} disabled={!controls || pending}
                  aria-label={t(locale, `browser.${action}`)} title={t(locale, `browser.${action}`)}
                  onClick={() => void command(() => bridge.browserUserNavAction(action))}><Icon size={14} /></button>
              ))}
            <input aria-label={t(locale, "browser.address")} value={address} readOnly={!manual}
              spellCheck={false} autoComplete="off" onChange={(event) => setAddress(event.target.value)} />
            <button type="button" className="v2-icon-btn" disabled={pending}
              aria-label={t(locale, "browser.stop")} title={t(locale, "browser.stop")}
              onClick={() => void command(() => bridge.stopBrowser())}><Moon size={14} /></button>
          </form>
          <div className={"v2-browser-control" + (manual ? " is-takeover" : "")}>
            <div>
              <strong>{t(locale, manual ? "browser.manual" : "browser.agent")}</strong>
              {manual && view.takeoverRisk && <small>{t(locale, `browser.risk.${view.takeoverRisk}`)}</small>}
              {manual && view.takeoverReason && <small>{view.takeoverReason}</small>}
              {manual && <small>{t(locale, "browser.privacy")}</small>}
            </div>
            <button type="button" className={manual ? "v2-btn-ink" : "v2-btn-ghost"}
              disabled={pending} onClick={() => void command(() => bridge.setBrowserTakeover(!manual))}>
              {t(locale, manual ? "browser.return" : "browser.takeover")}
            </button>
          </div>
          {manual && view.filePickerPending && (
            <button type="button" className="v2-btn-ghost" disabled={pending}
              onClick={() => void command(() => bridge.browserUserChooseFile())}>
              {t(locale, "browser.chooseFile")}
            </button>
          )}
          <div className={"v2-browser-viewport" + (manual ? " is-interactive" : "")}>
            {frame ? (
              <img ref={image} src={"data:image/jpeg;base64," + frame.jpeg} alt={t(locale, "browser.viewport")}
                draggable={false} onContextMenu={(event) => { if (manual) event.preventDefault(); }}
                onPointerDown={(event) => {
                  if (!manual) return;
                  const position = point(event.clientX, event.clientY);
                  if (!position || event.button > 2) return;
                  event.preventDefault();
                  event.currentTarget.setPointerCapture(event.pointerId);
                  keyboard.current?.focus({ preventScroll: true });
                  send({ kind: "pointer", phase: "down", ...position, button: (["left", "middle", "right"] as const)[event.button],
                    buttons: event.buttons & 7 });
                }}
                onPointerMove={(event) => {
                  if (!manual || performance.now() - lastMove.current < 32) return;
                  const position = point(event.clientX, event.clientY);
                  if (!position) return;
                  lastMove.current = performance.now();
                  send({ kind: "pointer", phase: "move", ...position, buttons: event.buttons & 7 });
                }}
                onPointerUp={(event) => {
                  if (!manual) return;
                  const position = point(event.clientX, event.clientY);
                  if (!position || event.button > 2) return;
                  send({ kind: "pointer", phase: "up", ...position, button: (["left", "middle", "right"] as const)[event.button],
                    buttons: event.buttons & 7 });
                }} />
            ) : <p>{t(locale, "browser.waiting")}</p>}
            {manual && (
              <textarea ref={keyboard} className="v2-browser-input" aria-label={t(locale, "browser.input")}
                spellCheck={false} autoComplete="off"
                onCompositionStart={() => { composing.current = true; }}
                onCompositionEnd={(event) => {
                  composing.current = false;
                  if (event.data) send({ kind: "text", text: event.data });
                  event.currentTarget.value = "";
                }}
                onChange={(event) => {
                  if (composing.current) return;
                  const text = event.currentTarget.value;
                  event.currentTarget.value = "";
                  if (text) send({ kind: "text", text });
                }}
                onPaste={(event) => {
                  event.preventDefault();
                  const text = event.clipboardData.getData("text");
                  if (text) send({ kind: "text", text });
                }}
                onKeyDown={(event) => {
                  event.stopPropagation();
                  if (event.nativeEvent.isComposing || event.key === "Process") return;
                  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "v") return;
                  if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) return;
                  event.preventDefault();
                  const modifiers = Number(event.altKey) | (Number(event.ctrlKey) << 1) |
                    (Number(event.metaKey) << 2) | (Number(event.shiftKey) << 3);
                  send({ kind: "key", key: event.key, code: event.code, pressed: true, modifiers });
                  send({ kind: "key", key: event.key, code: event.code, pressed: false, modifiers });
                }} />
            )}
          </div>
        </>
      )}
      {diagnostic && <p className="v2-browser-error" role="alert">{t(locale, "browser.failed")} · {diagnostic}</p>}
      {view.notices.length > 0 && <ul className="v2-browser-notices" aria-live="polite">
        {view.notices.map((notice, index) => <li key={index}>
          {t(locale, `browser.download.${notice.kind}`)} · {notice.name}
        </li>)}
      </ul>}
    </section>
  );
}
