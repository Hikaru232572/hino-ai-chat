/**
 * Hino 壁纸插件的 Scene 实时渲染页（在插件自有 loopback 源上运行）。
 *
 * 渲染核心是内置的 WebWallGL 3.0.1（MIT，`vendor/webwallgl/`），本页只做宿主适配：
 *   · URL：`mediaBase`（壁纸目录基址）、`fit` / `fps` / `volume`；
 *   · 状态：只有真实呈现首帧后才进入 `live`，`load()` 返回本身不算成功；
 *   · 观测：每 500ms 向父页发 `hino-wallpaper-probe`（阶段、来源、帧率、运行状态、
 *     签名、停帧时长、传输进度、错误），供父页与验收探针区分实时 / 回退 / 失败；
 *   · 回退：失败后按“作者内嵌视频 → 上次真实抓帧 → 自定义画面 → 空态”依次尝试；
 *   · 故障检测：资源传输停滞、运行中停帧、WebGL 上下文丢失都会给出明确原因。
 */
(() => {
  const params = new URLSearchParams(location.search);
  const mediaBase = params.get("mediaBase") || "";
  const fps = Number(params.get("fps")) || 60;
  const volume = Math.max(0, Math.min(1, Number(params.get("volume")) || 0));
  const previewUrl = params.get("preview") || "";
  const progressUrl = params.get("progress") || "";
  const captureUrl = params.get("capture") || "";
  const schemeColor = params.get("schemeColor") || "";
  const key = params.get("key") || "";
  const session = params.get("session") || "";
  const startPaused = params.get("paused") === "1";
  let paused = startPaused;
  let currentVolume = Math.max(0, Math.min(1, Number(params.get("volume")) || 0));
  let fallbackNode = null;
  // 属性覆盖来自背景页（URL 初始值 + 后续 setProps 消息）；只应用用户显式改过的属性。
  const rawProps = params.get("props") || "";
  let pendingProps = rawProps ? JSON.parse(rawProps) : {};
  // 工程默认值用于「恢复默认」：把被移除的覆盖重新写回默认值。
  const rawDefaults = params.get("propDefaults") || "";
  const propDefaults = rawDefaults ? JSON.parse(rawDefaults) : {};
  const FITS = new Set(["cover", "contain", "stretch"]);
  const fitOf = (value) => (FITS.has(value) ? value : "cover");

  const LOAD_TOTAL_TIMEOUT = 20000;
  const FIRST_FRAME_TIMEOUT = 8000;
  const TRANSFER_IDLE_TIMEOUT = 8000;
  const TRANSFER_START_TIMEOUT = 12000;
  const STALL_FALLBACK_MS = 10000;
  const FALLBACK_SOURCE_TIMEOUT = 8000;

  const host = document.getElementById("wp");
  const poster = document.getElementById("poster");

  const startedAt = performance.now();
  let inst = null;
  let phase = "loading";
  let source = "";
  let error = null;
  let firstFrameMs = null;
  let loadResolved = false;
  let loadResolvedAt = 0;
  let runningSince = 0;
  let stallSince = 0;
  let stallMs = 0;
  let contextLost = false;
  let lastSig = "0";
  let transfer = null;
  let transferNote = "";
  let transferStalled = "";
  let fallbackIndex = 0;
  let fallbackTimer = 0;
  let pollTimer = 0;
  let transferStalledAt = 0;
  let sigCanvas = null;
  let sigCtx = null;
  let destroyed = false;
  // 音频与媒体：背景页把系统音频频谱/媒体快照推进来，这里换成 WebWallGL 的拉取式桥。
  const audioLeft = new Float32Array(64);
  const audioRight = new Float32Array(64);
  let audioLevel = 0;
  let audioSilent = true;
  let audioMax = 0;
  let mediaSnapshot = null;
  const audioBridge = { snapshot: () => ({ left: audioLeft, right: audioRight }) };
  const mediaBridge = {
    hasMediaControl: true,
    get snapshot() {
      return mediaSnapshot;
    },
    play() {
      control("play");
    },
    pause() {
      control("pause");
    },
    playPause() {
      control("play-pause");
    },
    skipNext() {
      control("next");
    },
    skipPrevious() {
      control("previous");
    },
  };

  function control(action) {
    try {
      parent.postMessage({ type: "hino-wallpaper-media-control", key, session, action }, "*");
    } catch {
      /* 父页不存在时忽略 */
    }
  }

  function setAudioFrame(value) {
    const left = Array.isArray(value && value.left) ? value.left : [];
    const right = Array.isArray(value && value.right) ? value.right : [];
    const leftLimit = Math.min(left.length, audioLeft.length);
    const rightLimit = Math.min(right.length, audioRight.length);
    for (let index = 0; index < leftLimit; index += 1) audioLeft[index] = Math.max(0, Math.min(1, Number(left[index]) || 0));
    for (let index = 0; index < rightLimit; index += 1) audioRight[index] = Math.max(0, Math.min(1, Number(right[index]) || 0));
    audioLevel = Math.max(0, Math.min(1, Number(value && value.level) || 0));
    audioSilent = value ? value.silent === true : true;
    audioMax = 0;
    for (let index = 0; index < audioLeft.length; index += 1) {
      if (audioLeft[index] > audioMax) audioMax = audioLeft[index];
    }
  }

  function setMediaSnapshot(value) {
    mediaSnapshot = value && value.hasMedia ? value : null;
  }

  const sourcesUrl = params.get("sources") || "";
  const staticFallbackSources = [
    ["video", params.get("fallbackVideo")],
    ["frame", params.get("fallbackFrame")],
    ["custom", params.get("fallbackCustom")],
  ].filter((entry) => Boolean(entry[1]));
  // 回退时重新拉取来源：抓帧是在首帧之后才写回的，装配时参数可能还没有它。
  let fallbackSources = staticFallbackSources.slice();

  async function refreshFallbackSources() {
    if (!sourcesUrl) return;
    try {
      const response = await fetch(sourcesUrl, { cache: "no-store", signal: AbortSignal.timeout(3000) });
      if (!response.ok) return;
      const data = await response.json();
      const latest = [
        ["video", data.video],
        ["frame", data.frame],
        ["custom", data.custom],
      ].filter((entry) => Boolean(entry[1]));
      if (latest.length) fallbackSources = latest;
    } catch {
      /* 拉取失败时沿用装配时参数 */
    }
  }

  function post(message) {
    try {
      parent.postMessage({ type: "hino-wallpaper-probe", key, session, ...message }, "*");
    } catch {
      /* 父页不存在时忽略 */
    }
  }

  /** 画布取样：返回 16×16 签名，并判断画布是否完全没有内容（Alpha 全 0）。 */
  function readCanvas() {
    const canvas = inst && inst.canvas;
    if (!canvas || !canvas.width || !canvas.height) return null;
    try {
      if (!sigCanvas) {
        sigCanvas = document.createElement("canvas");
        sigCanvas.width = 16;
        sigCanvas.height = 16;
        sigCtx = sigCanvas.getContext("2d", { willReadFrequently: true });
      }
      sigCtx.clearRect(0, 0, 16, 16);
      sigCtx.drawImage(canvas, 0, 0, 16, 16);
      const data = sigCtx.getImageData(0, 0, 16, 16).data;
      let sum = 17;
      let opaque = false;
      for (let i = 0; i < data.length; i += 4) {
        if (data[i + 3] > 0) opaque = true;
        sum = (sum * 31 + data[i] + data[i + 1] * 3 + data[i + 2] * 7) % 2147483647;
      }
      return { sig: sum.toString(16), blank: !opaque };
    } catch (sampleError) {
      error = `画布取样失败：${(sampleError && sampleError.message) || sampleError}`;
      return null;
    }
  }

  function snapshot() {
    const stats = inst ? inst.stats : null;
    const canvas = inst ? inst.canvas : null;
    const sample = phase === "live" ? readCanvas() : null;
    const sig = sample ? sample.sig : "0";
    if (phase === "live" && sig !== "0") lastSig = sig;
    return {
      phase,
      source,
      error,
      fps: stats ? Math.round(stats.fps || 0) : 0,
      running: Boolean(stats && stats.running),
      paused: Boolean(stats && stats.paused),
      idle: Boolean(stats && stats.idle),
      occluded: Boolean(stats && stats.occluded),
      throttled: Boolean(stats && stats.throttled),
      sig,
      width: canvas ? canvas.width : 0,
      height: canvas ? canvas.height : 0,
      firstFrameMs,
      loadMs: loadResolved ? Math.round(loadResolvedAt - startedAt) : null,
      stallMs,
      contextLost,
      transfer,
      transferNote,
      transferStalled,
      visibility: document.visibilityState,
      audioLevel,
      audioSilent,
      audioMax,
      mediaHas: Boolean(mediaSnapshot),
      mediaTitle: mediaSnapshot ? String(mediaSnapshot.title || "") : "",
      mediaState: mediaSnapshot ? Number(mediaSnapshot.state) || 0 : 0,
      mediaThumbnail: Boolean(mediaSnapshot && mediaSnapshot.hasThumbnail),
    };
  }

  function report(message) {
    post({ ...snapshot(), message });
  }

  function setPhase(next, nextSource) {
    phase = next;
    if (typeof nextSource === "string") source = nextSource;
  }

  /** 恢复默认：把指定属性（缺省为全部）写回工程默认值。 */
  function resetProps(names) {
    const values = {};
    for (const name of names || Object.keys(propDefaults)) {
      if (propDefaults[name] !== undefined) values[name] = propDefaults[name];
      delete pendingProps[name];
    }
    if (Object.keys(values).length) applyProps(values);
  }
  /** 应用属性覆盖：inst.setProperties 会把值包成 {value} 交给场景。 */
  function applyProps(values) {
    if (!values || !Object.keys(values).length) return;
    pendingProps = { ...pendingProps, ...values };
    if (!inst) return;
    try {
      inst.setProperties(values);
    } catch (propError) {
      report(`属性应用失败：${(propError && propError.message) || propError}`);
    }
  }

  function enterLive() {
    if (phase === "live" || destroyed) return;
    const sample = readCanvas();
    setPhase("live", "live");
    error = null;
    firstFrameMs = Math.round(performance.now() - startedAt);
    if (poster) poster.classList.remove("visible");
    try {
      inst.setVolume(volume);
    } catch {
      /* 音量设置失败不影响出帧 */
    }
    lastSig = sample ? sample.sig : "0";
    report("首帧已呈现，进入实时渲染");
    if (startPaused) {
      try {
        inst.pause();
      } catch {
        /* 首帧后暂停失败不影响单帧画面 */
      }
    }
    window.setTimeout(() => void uploadCapture(), 500);
  }

  async function enterFallback(reason) {
    if (phase === "fallback" || destroyed) return;
    const text = String((reason && reason.message) || reason || "Scene 实时渲染不可用");
    clearInterval(pollTimer);
    if (phase === "live" || phase === "loading") {
      error = text;
    }
    setPhase("fallback", "");
    stallSince = 0;
    stallMs = 0;
    try {
      if (inst && inst.canvas) inst.canvas.style.display = "none";
    } catch {
      /* 已释放 */
    }
    try {
      inst.release();
    } catch {
      /* 已释放 */
    }
    if (poster) poster.style.display = "none";
    report(`实时渲染失败：${text}`);
    fallbackIndex = 0;
    await refreshFallbackSources();
    if (destroyed) return;
    tryNextFallback();
  }

  /** 回退链：作者内嵌视频 → 上次真实抓帧 → 自定义画面 → 空态。 */
  function tryNextFallback() {
    if (destroyed) return;
    const entry = fallbackSources[fallbackIndex];
    fallbackIndex += 1;
    if (!entry) {
      setPhase("fallback", "empty");
      if (schemeColor) document.body.style.background = schemeColor;
      report("没有可用的回退画面，已显示空态");
      return;
    }
    const [name, url] = entry;
    let settled = false;
    let node = null;
    const finish = (ok) => {
      if (settled || destroyed) return;
      settled = true;
      clearTimeout(fallbackTimer);
      fallbackTimer = 0;
      if (ok) {
        setPhase("fallback", name);
        report(`已显示回退来源：${name}`);
      } else {
        if (node) node.remove();
        tryNextFallback();
      }
    };
    fallbackTimer = window.setTimeout(() => finish(false), FALLBACK_SOURCE_TIMEOUT);
    if (name === "video") {
      node = document.createElement("video");
      node.className = "we-fallback";
      node.autoplay = !paused;
      node.loop = true;
      node.playsInline = true;
      node.muted = currentVolume <= 0;
      node.volume = currentVolume;
      node.addEventListener("loadeddata", () => finish(true), { once: true });
      node.addEventListener("playing", () => finish(true), { once: true });
      node.addEventListener("error", () => finish(false), { once: true });
      node.src = url;
      host.appendChild(node);
      fallbackNode = node;
      if (!paused) node.play().catch(() => finish(false));
      return;
    }
    node = document.createElement("img");
    node.className = "we-fallback";
    node.alt = "";
    node.addEventListener("load", () => finish(true), { once: true });
    node.addEventListener("error", () => finish(false), { once: true });
    node.src = url;
    host.appendChild(node);
  }

  /** 首帧成功后把真实画面写回插件数据目录，供下一次装配失败时作为回退来源。 */
  async function uploadCapture() {
    if (!captureUrl || !inst || phase !== "live") return;
    const canvas = inst.canvas;
    if (!canvas || !canvas.width) return;
    try {
      const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
      if (!blob || phase !== "live") return;
      await fetch(captureUrl, {
        method: "POST",
        headers: { "Content-Type": "image/png" },
        body: blob,
        cache: "no-store",
      });
    } catch {
      /* 抓帧写回失败不影响实时画面 */
    }
  }

  function watchContextLoss() {
    const canvas = inst && inst.canvas;
    if (!canvas) return;
    canvas.addEventListener(
      "webglcontextlost",
      (event) => {
        event.preventDefault();
        contextLost = true;
        enterFallback("WebGL 上下文丢失");
      },
      false,
    );
  }

  async function pollProgress() {
    if (!progressUrl || phase !== "loading") return;
    try {
      const response = await fetch(progressUrl, { cache: "no-store" });
      if (!response.ok) return;
      const data = await response.json();
      transfer = data.transfer || null;
      const now = Date.now();
      if (transfer) {
        const idleMs = now - transfer.lastAt;
        transferNote = transfer.done
          ? `${transfer.path} 已读取 ${transfer.bytes}/${transfer.total} 字节`
          : `${transfer.path} 已读取 ${transfer.bytes}/${transfer.total} 字节，${Math.round(idleMs / 1000)}s 无新增`;
      } else {
        transferNote = `尚未建立传输（${Math.round((performance.now() - startedAt) / 1000)}s）`;
      }
    } catch {
      /* 传输进度只用于诊断，不可达时不影响渲染 */
    }
  }

  function transferStallReason(now) {
    const elapsed = now - startedAt;
    if (!transfer) {
      return elapsed > TRANSFER_START_TIMEOUT ? `资源传输未开始（${Math.round(elapsed / 1000)}s 内没有清单请求）` : "";
    }
    if (transfer.done) {
      return elapsed > TRANSFER_START_TIMEOUT ? `清单已读取，但 ${Math.round(elapsed / 1000)}s 内没有后续场景包传输` : "";
    }
    const idle = Date.now() - transfer.lastAt;
    if (transfer.bytes === 0) {
      return idle > TRANSFER_IDLE_TIMEOUT ? "场景包传输未收到首字节" : "";
    }
    return idle > TRANSFER_IDLE_TIMEOUT
      ? `场景包传输停滞（${transfer.bytes}/${transfer.total} 字节）`
      : "";
  }

  function tick() {
    if (destroyed) return;
    const now = performance.now();
    if (phase === "loading") {
      const stats = inst ? inst.stats : null;
      if (stats && stats.running) {
        if (!runningSince) runningSince = now;
        const sample = readCanvas();
        // 真实首帧：引擎已呈现帧；若画布全透明（少数场景），再等 1s 确认循环在推进。
        if (!sample || !sample.blank || now - runningSince > 1000) enterLive();
      } else {
        runningSince = 0;
      }
      const stall = transferStallReason(now);
      if (stall && !transferStalled) {
        transferStalled = stall;
        transferStalledAt = now;
        report(`资源传输异常：${stall}`);
      }
      if (loadResolved && !firstFrameMs && now - loadResolvedAt > FIRST_FRAME_TIMEOUT) {
        enterFallback(`首帧超时：装配已返回 ${Math.round((now - loadResolvedAt) / 1000)}s，但没有呈现任何帧`);
        return;
      }
      if (!loadResolved && now - startedAt > LOAD_TOTAL_TIMEOUT) {
        enterFallback(`装配超时 ${Math.round((now - startedAt) / 1000)}s${transferNote ? `（${transferNote}）` : ""}`);
        return;
      }
      if (transferStalled && now - transferStalledAt > 3000) {
        enterFallback(transferStalled);
        return;
      }
    }
    if (phase === "live") {
      const stats = inst ? inst.stats : null;
      const noFrames = !stats || !stats.running;
      const inhibited = !stats || stats.paused || stats.occluded || stats.throttled;
      if (noFrames && !inhibited && document.visibilityState === "visible") {
        if (!stallSince) stallSince = Date.now();
        stallMs = Date.now() - stallSince;
        if (stallMs > STALL_FALLBACK_MS) {
          enterFallback(`运行中停帧 ${Math.round(stallMs / 1000)}s：引擎未暂停，但没有新帧`);
          return;
        }
      } else {
        stallSince = 0;
        stallMs = 0;
      }
    }
    post(snapshot());
  }

  if (previewUrl && poster) {
    poster.style.backgroundImage = `url("${previewUrl.replace(/"/g, "%22")}")`;
    poster.classList.add("visible");
  }

  window.__wpStats = {
    frame: () => snapshot(),
    sample: () => {
      const sample = readCanvas();
      return sample ? sample.sig : "0";
    },
    lastSig: () => lastSig,
    transfer: () => ({ transfer, note: transferNote, stalled: transferStalled }),
  };

  window.__wp = {
    setFit(value) {
      if (inst) inst.setFit(fitOf(value));
    },
    setVolume(value) {
      currentVolume = Math.max(0, Math.min(1, Number(value) || 0));
      if (inst) inst.setVolume(currentVolume);
      if (fallbackNode && fallbackNode.tagName === "VIDEO") {
        fallbackNode.muted = currentVolume <= 0;
        fallbackNode.volume = currentVolume;
      }
    },
    setFps(value) {
      const next = Math.max(1, Math.min(120, Number(value) || fps));
      if (inst && typeof inst.setFps === "function") inst.setFps(next);
    },
    setProps(value) {
      applyProps(value);
    },
    resetProps(names) {
      resetProps(names);
    },
    props() {
      return inst ? inst.getProperties() : { ...pendingProps };
    },
    pause() {
      paused = true;
      if (inst) inst.pause();
      if (fallbackNode && fallbackNode.tagName === "VIDEO") fallbackNode.pause();
    },
    resume() {
      paused = false;
      if (inst) inst.resume();
      if (fallbackNode && fallbackNode.tagName === "VIDEO") fallbackNode.play().catch(() => {});
    },
    retry() {
      location.reload();
    },
    capture(maxWidth) {
      const source = inst && inst.canvas;
      if (!source || !source.width || !source.height) return null;
      try {
        const limit = maxWidth && maxWidth > 0 ? maxWidth : 0;
        if (!limit || source.width <= limit) return source.toDataURL("image/jpeg", 0.85);
        const off = document.createElement("canvas");
        off.width = limit;
        off.height = Math.max(1, Math.round(source.height * (limit / source.width)));
        const ctx = off.getContext("2d");
        ctx.drawImage(source, 0, 0, off.width, off.height);
        return off.toDataURL("image/jpeg", 0.85);
      } catch (captureError) {
        error = `抓帧失败：${(captureError && captureError.message) || captureError}`;
        return null;
      }
    },
    getState() {
      return snapshot();
    },
    setAudio(value) {
      setAudioFrame(value);
    },
    setMedia(value) {
      setMediaSnapshot(value);
    },
    getAudio() {
      return { level: audioLevel, silent: audioSilent, max: audioMax };
    },
    getMedia() {
      return mediaSnapshot;
    },
  };

  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.type !== "hino-scene-cmd") return;
    if (data.cmd === "setFit") window.__wp.setFit(data.value);
    if (data.cmd === "setVolume") window.__wp.setVolume(data.value);
    if (data.cmd === "setFps") window.__wp.setFps(data.value);
    if (data.cmd === "setProps") window.__wp.setProps(data.value);
    if (data.cmd === "resetProps") window.__wp.resetProps(data.names);
    if (data.cmd === "pause") window.__wp.pause();
    if (data.cmd === "resume") window.__wp.resume();
    if (data.cmd === "setAudio") window.__wp.setAudio(data.value);
    if (data.cmd === "setMedia") window.__wp.setMedia(data.value);
  });

  window.addEventListener("pagehide", () => {
    destroyed = true;
    clearInterval(pollTimer);
    try {
      inst.destroy();
    } catch {
      /* 已销毁 */
    }
  });

  if (!globalThis.WebWallGL) {
    enterFallback("WebWallGL 引擎未加载（./engine/webwallgl.global.min.js）");
    return;
  }

  const { createScene, httpSource } = globalThis.WebWallGL;
  try {
    inst = createScene(host, { fit: fitOf(params.get("fit")), fps, volume, renderDpr: 0 });
  } catch (createError) {
    enterFallback(`创建场景实例失败：${(createError && createError.message) || createError}`);
    return;
  }
  inst.on("error", (engineError) => enterFallback(`引擎错误：${(engineError && engineError.message) || engineError}`));
  try {
    if (typeof inst.setAudio === "function") inst.setAudio(audioBridge);
    if (typeof inst.setMedia === "function") inst.setMedia(mediaBridge);
  } catch (bridgeError) {
    report(`音频/媒体桥接入失败：${(bridgeError && bridgeError.message) || bridgeError}`);
  }
  watchContextLoss();

  pollTimer = window.setInterval(() => void pollProgress(), 1000);
  window.setInterval(tick, 500);
  post(snapshot());

  if (!mediaBase) {
    enterFallback("缺少 mediaBase（壁纸目录基址）");
    return;
  }
  inst
    .load(httpSource(mediaBase))
    .then(() => {
      if (phase !== "loading") return;
      loadResolved = true;
      loadResolvedAt = performance.now();
      applyProps(pendingProps);
      report("装配已返回，等待首个真实画面");
    })
    .catch((loadError) => enterFallback(`装配失败：${(loadError && loadError.message) || loadError}`));
})();
