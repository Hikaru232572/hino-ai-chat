import { useEffect, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { bridge } from "../bridge";
import type { RealtimeRoute } from "../types";
import pcmWorkletUrl from "../realtime-pcm.js?url&no-inline";

const rate = 24000;
interface LiveSession {
  audio: AudioContext;
  sessionId?: string;
  stream?: MediaStream;
  pending: number;
  playAt: number;
  releaseReady?: () => void;
}

function end(session: LiveSession | null) {
  if (!session) return;
  session.releaseReady?.();
  session.stream?.getTracks().forEach((track) => track.stop());
  void session.audio.close().catch(() => {});
  if (session.sessionId) void bridge.stopRealtime(session.sessionId).catch(() => {});
}

export function RealtimeOperations({ conversationId }: { conversationId: string }) {
  const live = useRef<LiveSession | null>(null);
  const [routes, setRoutes] = useState<RealtimeRoute[]>([]);
  const [modelRef, setModelRef] = useState("");
  const [open, setOpen] = useState(false);
  const [phase, setPhase] = useState<"idle" | "starting" | "open">("idle");
  const [transcript, setTranscript] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let disposed = false;
    void bridge.realtimeModelRoutes().then((next) => {
      if (disposed) return;
      setRoutes(next);
      setModelRef((current) => next.some((model) => model.modelRef === current)
        ? current : next[0]?.modelRef ?? "");
    }).catch((reason) => { if (!disposed) setError(String(reason)); });
    return () => { disposed = true; };
  }, [open]);
  useEffect(() => () => {
    const current = live.current;
    live.current = null;
    end(current);
  }, []);

  function stop() {
    const current = live.current;
    live.current = null;
    end(current);
    setPhase("idle");
  }

  async function start() {
    if (live.current || !modelRef) return;
    setError("");
    setTranscript("");
    setPhase("starting");
    let current: LiveSession | undefined;
    try {
      const audio = new AudioContext({ sampleRate: rate });
      current = { audio, pending: 0, playAt: 0 };
      const run = current;
      live.current = run;
      if (audio.sampleRate !== rate) throw new Error("此设备无法建立 24 kHz 音频会话。");
      await audio.resume();
      await audio.audioWorklet.addModule(pcmWorkletUrl);
      if (live.current !== run) return;
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
      });
      if (live.current !== run) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      run.stream = stream;
      let resolveReady!: () => void;
      const ready = new Promise<void>((resolve) => { resolveReady = resolve; });
      run.releaseReady = resolveReady;
      const sessionId = await bridge.startRealtime(conversationId, modelRef, (event) => {
        if (live.current !== run) return;
        if (event.kind === "ready") resolveReady();
        if (event.kind === "error") {
          setError(event.message);
          stop();
          resolveReady();
        }
        if (event.kind === "closed") {
          stop();
          resolveReady();
        }
        if (event.kind === "transcript") {
          setTranscript((prior) => (prior + event.delta).slice(-12000));
        }
        if (event.kind === "audio" && event.bytes.length) {
          if (run.playAt - audio.currentTime > 4) {
            setError("实时音频播放缓冲超过上限。");
            stop();
            return;
          }
          const samples = new DataView(new Uint8Array(event.bytes).buffer);
          const buffer = audio.createBuffer(1, samples.byteLength / 2, rate);
          const output = buffer.getChannelData(0);
          for (let i = 0; i < output.length; i += 1) output[i] = samples.getInt16(i * 2, true) / 32768;
          const source = audio.createBufferSource();
          source.buffer = buffer;
          source.connect(audio.destination);
          run.playAt = Math.max(run.playAt, audio.currentTime);
          source.start(run.playAt);
          run.playAt += buffer.duration;
        }
      });
      run.sessionId = sessionId;
      if (live.current !== run) {
        await bridge.stopRealtime(sessionId);
        return;
      }
      await ready;
      if (live.current !== run) return;
      const capture = audio.createMediaStreamSource(stream);
      const worklet = new AudioWorkletNode(audio, "hino-realtime-pcm", {
        numberOfInputs: 1, numberOfOutputs: 1, channelCount: 1,
      });
      capture.connect(worklet).connect(audio.destination);
      worklet.port.onmessage = (event: MessageEvent<ArrayBuffer>) => {
        if (live.current !== run) return;
        if (run.pending >= 4) {
          setError("实时音频发送缓冲超过上限。");
          stop();
          return;
        }
        run.pending += 1;
        void bridge.sendRealtime(sessionId, Array.from(new Uint8Array(event.data)))
          .catch((reason) => {
            if (live.current !== run) return;
            setError(String(reason));
            stop();
          }).finally(() => { run.pending -= 1; });
      };
      setPhase("open");
    } catch (reason) {
      if (!current || live.current === current) {
        setError(String(reason));
        stop();
      }
    }
  }

  if (routes.length === 0 && !open) return null;
  return <Dialog.Root open={open} onOpenChange={(next) => { if (!next) stop(); setOpen(next); }}>
    <Dialog.Trigger className="composer-model-trigger">实时语音</Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="confirm-overlay" />
      <Dialog.Content className="confirm-dialog workspace-dialog media-operations">
        <Dialog.Title>实时语音</Dialog.Title>
        <Dialog.Description>Hino 会先请求麦克风权限，再请你确认发送对象。此会话不保存录音。</Dialog.Description>
        <label>模型 <select value={modelRef} disabled={phase !== "idle"} onChange={(event) => setModelRef(event.target.value)}>
          {routes.map((model) => <option value={model.modelRef} key={model.modelRef}>{model.modelName}</option>)}
        </select></label>
        {error && <p className="form-error" role="alert">{error}</p>}
        {transcript && <p className="native-sources">{transcript}</p>}
        {phase === "idle"
          ? <button className="primary-button" disabled={!modelRef} onClick={() => void start()}>确认并开启</button>
          : <button className="secondary-button" onClick={stop}>{phase === "starting" ? "取消连接" : "停止麦克风"}</button>}
        <Dialog.Close className="secondary-button">关闭</Dialog.Close>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
