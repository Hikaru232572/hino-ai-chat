(() => {
  const root = document.documentElement;
  const stage = document.getElementById("stage");
  const dim = document.getElementById("dim");
  const notice = document.getElementById("notice");

  let config = {};
  let inventory = null;
  let origin = "";
  let token = "";
  let mediaToken = "";
  let slideTimer = 0;
  let slideItem = null;
  let slideList = [];
  let slideIndex = 0;
  let loadSequence = 0;
  let renderSequence = 0;
  const renderInstance = `bg-${Date.now().toString(36)}-${Math.random().toString(16).slice(2, 10)}`;
  let sceneSig = "";
  let sceneChanges = 0;
  let sceneWatchdog = 0;
  let sceneItem = null;
  let sceneSequence = 0;
  let sceneStatusSignature = "";
  let sceneFrame = null;
  let sceneSession = "";
  let sceneKey = "";
  let webFrame = null;
  let webSession = "";
  let webKey = "";
  let propsTimer = 0;
  let webPropsVersion = -1;
  let scenePropsVersion = -1;
  let sceneApplied = new Set();
  let retryTimer = 0;
  let lastRetryToken = 0;
  let rotationTimer = 0;
  let rotationSignature = "";

  const sourceLabels = {
    live: "实时渲染",
    video: "作者内嵌视频",
    frame: "上次成功画面",
    custom: "自定义画面",
    empty: "空状态（没有可用画面）",
  };

  const reportScene = (item, state, source, error, firstFrameMs) => {
    if (!item || !sceneSession) return;
    const signature = `${sceneSession}|${item.key}|${state}|${source}|${error}|${firstFrameMs ?? ""}`;
    if (signature === sceneStatusSignature) return;
    sceneStatusSignature = signature;
    window
      .hino.request("server.call", {
        method: "scene.report",
        params: { key: item.key, session: sceneSession, state, source, error, firstFrameMs: firstFrameMs ?? null },
      })
      .catch(() => {});
  };

  const armSceneWatchdog = () => {
    if (sceneWatchdog) window.clearTimeout(sceneWatchdog);
    if (!sceneItem) return;
    const item = sceneItem;
    sceneWatchdog = window.setTimeout(() => {
      sceneWatchdog = 0;
      root.dataset.sceneWatchdog = "timeout";
      showNotice("error", `Scene 渲染页超过 12s 没有响应：${item.title}`);
      reportScene(item, "error", "", "渲染页无响应", null);
    }, 12000);
  };

  const setState = (state, extra = {}) => {
    root.dataset.render = state;
    for (const [key, value] of Object.entries(extra)) {
      root.dataset[key] = String(value);
    }
  };

  const showNotice = (kind, text) => {
    notice.dataset.kind = kind;
    notice.textContent = text;
    notice.classList.add("visible");
    setState(kind);
  };

  const hideNotice = () => {
    notice.classList.remove("visible");
    notice.textContent = "";
  };

  const mediaUrl = (key, relPath) => {
    const encoded = String(relPath || "")
      .split("/")
      .filter(Boolean)
      .map((piece) => encodeURIComponent(piece))
      .join("/");
    return `${origin}/p/${token}/${key}/${encoded}`;
  };

  const objectFit = () => {
    const fit = String(config.fit || "cover");
    if (fit === "center") return "none";
    if (fit === "fill") return "fill";
    if (fit === "contain") return "contain";
    return "cover";
  };

  const sceneFit = () => {
    const fit = String(config.fit || "cover");
    if (fit === "fill") return "stretch";
    if (fit === "contain" || fit === "center") return "contain";
    return "cover";
  };

  const fpsValue = () => {
    const fps = Number(config.sceneFps);
    return Number.isFinite(fps) && fps > 0 ? fps : 60;
  };

  const rateValue = () => {
    const rate = Number(config.playbackRate);
    return Number.isFinite(rate) && rate > 0 ? rate : 1;
  };

  const volumeValue = () => (config.mute === false ? Math.max(0, Math.min(1, (Number(config.volume) || 0) / 100)) : 0);

  const applyDim = () => {
    const value = Math.max(0, Math.min(80, Number(config.dim) || 0));
    dim.style.background = `rgba(0, 0, 0, ${value / 100})`;
    root.dataset.dim = String(value);
  };

  const applyFlip = (node) => {
    node.style.transform = config.flip === true ? "scaleX(-1)" : "";
  };

  const releaseRender = (seq) => {
    window.hino
      .request("server.call", { method: "media.release", params: { instance: renderInstance, seq: Number(seq) || 0 } })
      .catch(() => {});
  };

  const disposeChild = (child) => {
    if (child.tagName === "VIDEO") {
      child.pause();
      child.removeAttribute("src");
      child.load();
    }
    if (child.tagName === "IFRAME") {
      child.src = "about:blank";
    }
    child.remove();
  };

  const clearStage = ({ keepNodes = false } = {}) => {
    if (slideTimer) {
      window.clearInterval(slideTimer);
      slideTimer = 0;
    }
    if (sceneWatchdog) {
      window.clearTimeout(sceneWatchdog);
      sceneWatchdog = 0;
    }
    if (propsTimer) {
      window.clearInterval(propsTimer);
      propsTimer = 0;
    }
    if (!keepNodes) {
      for (const child of [...stage.children]) disposeChild(child);
    }
    sceneSig = "";
    sceneChanges = 0;
    sceneItem = null;
    sceneFrame = null;
    sceneSession = "";
    sceneKey = "";
    sceneSequence += 1;
    webFrame = null;
    webSession = "";
    webKey = "";
    webPropsVersion = -1;
    scenePropsVersion = -1;
    sceneApplied = new Set();
    slideItem = null;
    slideList = [];
    slideIndex = 0;
    for (const key of [
      "sceneState",
      "sceneFps",
      "sceneRunning",
      "sceneSig",
      "sceneChanges",
      "sceneCanvas",
      "sceneLoad",
      "sceneError",
      "sceneId",
      "sceneKey",
      "sceneSession",
      "sceneSource",
      "sceneFirstFrame",
      "sceneStalled",
      "sceneTransfer",
      "sceneWatchdog",
      "web",
      "webReady",
      "webProps",
      "webSession",
      "webKey",
      "sceneProps",
    ]) {
      delete root.dataset[key];
    }
  };

  const switchTransition = () => {
    const mode = String(config.switchTransition || "cut");
    return ["cut", "fade", "push", "wipe", "iris", "zoom", "bars"].includes(mode) ? mode : "cut";
  };

  const switching = (node, previous) => {
    const mode = switchTransition();
    if (mode === "cut" || !previous.length || typeof node.animate !== "function") {
      for (const old of previous) disposeChild(old);
      return;
    }
    root.dataset.switchTransition = mode;
    root.dataset.switchAnimations = String(Number(root.dataset.switchAnimations || 0) + 1);
    const flip = config.flip === true ? " scaleX(-1)" : "";
    const effects = {
      fade: {
        in: [{ opacity: 0 }, { opacity: 1 }],
        out: [{ opacity: 1 }, { opacity: 0 }],
      },
      push: {
        in: [{ transform: `translateX(100%)${flip}` }, { transform: `translateX(0)${flip}` }],
        out: [{ transform: `translateX(0)${flip}` }, { transform: `translateX(-100%)${flip}` }],
      },
      wipe: {
        in: [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0 0 0 0)" }],
        out: [{ clipPath: "inset(0 0 0 0)" }, { clipPath: "inset(0 0 0 100%)" }],
      },
      iris: {
        in: [{ clipPath: "circle(0% at 50% 50%)" }, { clipPath: "circle(75% at 50% 50%)" }],
        out: [{ opacity: 1 }, { opacity: 0 }],
      },
      zoom: {
        in: [{ transform: `scale(1.15)${flip}`, opacity: 0 }, { transform: `scale(1)${flip}`, opacity: 1 }],
        out: [{ transform: `scale(1)${flip}`, opacity: 1 }, { transform: `scale(0.9)${flip}`, opacity: 0 }],
      },
      bars: {
        in: [
          { maskImage: "repeating-linear-gradient(90deg, #000 0 8%, transparent 8% 10%)", maskSize: "0% 100%" },
          { maskImage: "repeating-linear-gradient(90deg, #000 0 8%, transparent 8% 10%)", maskSize: "100% 100%" },
        ],
        out: [{ opacity: 1 }, { opacity: 0 }],
      },
    };
    const effect = effects[mode] || effects.fade;
    const timing = { duration: 420, easing: "cubic-bezier(0.4, 0, 0.2, 1)" };
    node.style.clipPath = "";
    node.style.maskImage = "";
    if (mode === "bars") node.style.maskImage = "repeating-linear-gradient(90deg, #000 0 8%, transparent 8% 10%)";
    node.animate(effect.in, timing);
    for (const old of previous) {
      old.animate(effect.out, timing).finished.then(() => disposeChild(old)).catch(() => disposeChild(old));
    }
  };

  const commit = (node) => {
    const previous = [...stage.children];
    stage.append(node);
    applyFlip(node);
    switching(node, previous);
  };

  const makeImage = (item, relPath) => {
    const image = document.createElement("img");
    image.alt = "";
    image.draggable = false;
    image.style.objectFit = objectFit();
    image.addEventListener("load", () => {
      if (!stage.contains(image)) return;
      root.dataset.image = image.naturalWidth > 0 ? "1" : "0";
      setState("image", { width: image.naturalWidth, height: image.naturalHeight });
    });
    image.addEventListener("error", () => {
      if (!stage.contains(image)) return;
      showNotice("error", `图片壁纸加载失败：${item.title}`);
      setState("error", { image: "0" });
    });
    image.src = mediaUrl(item.key, relPath);
    commit(image);
  };

  const makeVideo = (item) => {
    const video = document.createElement("video");
    video.autoplay = false;
    video.loop = true;
    video.playsInline = true;
    video.muted = config.mute !== false;
    video.volume = volumeValue();
    video.playbackRate = rateValue();
    video.style.objectFit = objectFit();
    video.addEventListener("loadedmetadata", () => {
      root.dataset.video = "metadata";
      root.dataset.duration = video.duration.toFixed(3);
      video.playbackRate = rateValue();
      if (config.paused === true) {
        video.pause();
      } else {
        video.play().catch((error) => {
          root.dataset.play = String(error.name);
        });
      }
      setState("video", { duration: video.duration.toFixed(3) });
    });
    video.addEventListener("seeked", () => {
      root.dataset.seek = "ok";
      root.dataset.currentTime = video.currentTime.toFixed(2);
    });
    video.addEventListener("timeupdate", () => {
      if (video.currentTime > 0) root.dataset.currentTime = video.currentTime.toFixed(2);
    });
    video.addEventListener("error", () => {
      if (!stage.contains(video)) return;
      root.dataset.video = "error";
      showNotice("error", `视频壁纸加载失败：${item.title}`);
    });
    video.src = mediaUrl(item.key, item.file);
    commit(video);
    setState("video", { muted: video.muted ? "1" : "0" });
  };

  const sendWeb = (op, extra = {}) => {
    if (!webFrame || !webFrame.contentWindow) return false;
    try {
      webFrame.contentWindow.postMessage({ __hinoWe: 1, op, ...extra }, "*");
      return true;
    } catch {
      return false;
    }
  };

  const syncWebProps = async (force) => {
    if (!webKey) return;
    try {
      const data = await window.hino.request("server.call", { method: "props.get", params: { key: webKey } });
      if (data.key !== webKey) return;
      if (!force && Number(data.version) === webPropsVersion) return;
      webPropsVersion = Number(data.version);
      const wire = {};
      for (const def of data.defs || []) {
        if (def.value !== null && def.value !== undefined) wire[def.name] = { value: def.value };
      }
      sendWeb("props", { props: wire });
      root.dataset.webProps = String(webPropsVersion);
    } catch {
      /* 属性快照失败不阻断壁纸播放 */
    }
  };

  const startPropsPolling = () => {
    if (propsTimer) return;
    propsTimer = window.setInterval(() => {
      void syncWebProps(false);
      void syncSceneProps(false);
    }, 1500);
  };

  const sendScene = (cmd, extra = {}) => {
    if (!sceneFrame || !sceneFrame.contentWindow) return false;
    try {
      sceneFrame.contentWindow.postMessage({ type: "hino-scene-cmd", cmd, ...extra }, "*");
      return true;
    } catch {
      return false;
    }
  };

  /** Scene 属性覆盖：只发用户改过的属性，场景运行时按 applyUserProperties 即时生效。 */
  const syncSceneProps = async (force) => {
    if (!sceneKey) return;
    try {
      const data = await window.hino.request("server.call", { method: "props.snapshot", params: { key: sceneKey } });
      if (data.key !== sceneKey) return;
      if (!force && Number(data.version) === scenePropsVersion) return;
      scenePropsVersion = Number(data.version);
      const overrides = data.overrides || {};
      const names = Object.keys(overrides);
      const removed = [...sceneApplied].filter((name) => !names.includes(name));
      if (removed.length) sendScene("resetProps", { names: removed });
      if (names.length) sendScene("setProps", { value: overrides });
      sceneApplied = new Set(names);
      root.dataset.sceneProps = String(scenePropsVersion);
    } catch {
      /* 属性快照失败不阻断壁纸渲染 */
    }
  };

  // ── 系统媒体桥：频谱 20Hz、正在播放 1Hz ──
  const EMPTY_BANDS = new Array(64).fill(0);
  let audioTimer = 0;
  let nowTimer = 0;
  let audioGeneration = 0;
  let nowGeneration = 0;
  let audioBackoffUntil = 0;
  let nowBackoffUntil = 0;
  let lastAudio = { bands: EMPTY_BANDS, level: 0, silent: true, ok: true };
  let lastNow = null;

  const mediaFlag = (name) => config[name] !== false;

  const fetchMediaJson = async (url) => {
    const controller = new AbortController();
    const timer = window.setTimeout(() => controller.abort(), 3000);
    try {
      const response = await fetch(url, { signal: controller.signal, cache: "no-store" });
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      return await response.json();
    } finally {
      window.clearTimeout(timer);
    }
  };

  const pushAudioFrame = (bands, level, silent) => {
    const norm = bands.map((value) => Math.max(0, Math.min(255, Number(value) || 0)) / 255);
    sendScene("setAudio", { value: { left: norm, right: norm, level, silent } });
    sendWeb("audio", { channels: [[...norm, ...norm]] });
  };

  const stopMediaPolling = () => {
    audioGeneration += 1;
    nowGeneration += 1;
    if (audioTimer) {
      window.clearTimeout(audioTimer);
      audioTimer = 0;
    }
    if (nowTimer) {
      window.clearTimeout(nowTimer);
      nowTimer = 0;
    }
  };

  const tickAudio = async (generation) => {
    if (generation !== audioGeneration || !mediaFlag("mediaAudio") || !origin || !mediaToken) return;
    if (audioBackoffUntil > Date.now()) {
      audioTimer = window.setTimeout(() => void tickAudio(generation), audioBackoffUntil - Date.now());
      return;
    }
    try {
      const value = await fetchMediaJson(`${origin}/spectrum/${mediaToken}`);
      if (generation !== audioGeneration) return;
      if (!value || value.ok === false) throw new Error(String((value && value.reason) || "media audio unavailable"));
      const bands = Array.isArray(value.bands) && value.bands.length ? value.bands : EMPTY_BANDS;
      lastAudio = { bands, level: Number(value.level) || 0, silent: value.silent === true, ok: true };
      root.dataset.mediaAudio = lastAudio.silent ? "silent" : "running";
      root.dataset.mediaAudioLevel = lastAudio.level.toFixed(3);
      root.dataset.mediaAudioMax = String(Math.max(...bands));
      root.dataset.mediaAudioReason = "";
      pushAudioFrame(bands, lastAudio.level, lastAudio.silent);
      audioTimer = window.setTimeout(() => void tickAudio(generation), 50);
    } catch (error) {
      if (generation !== audioGeneration) return;
      lastAudio = { bands: EMPTY_BANDS, level: 0, silent: true, ok: false };
      root.dataset.mediaAudio = "error";
      root.dataset.mediaAudioReason = String((error && error.message) || error);
      pushAudioFrame(EMPTY_BANDS, 0, true);
      audioBackoffUntil = Date.now() + 5000;
      audioTimer = window.setTimeout(() => void tickAudio(generation), 5000);
    }
  };

  const rgb = (color) => {
    const part = (value) => Math.max(0, Math.min(255, Math.round((Number(value) || 0) * 255)));
    return `rgb(${part(color && color.x)}, ${part(color && color.y)}, ${part(color && color.z)})`;
  };

  const applyNow = (now, forceWeb = false) => {
    const previous = lastNow;
    const force = forceWeb === true;
    lastNow = now;
    const has = Boolean(now && now.hasMedia);
    if (has) {
      root.dataset.mediaNow = now.state === 1 ? "playing" : now.state === 2 ? "paused" : "stopped";
      root.dataset.mediaTitle = String(now.title || "");
      root.dataset.mediaArtist = String(now.artist || "");
      root.dataset.mediaPosition = Number(now.position || 0).toFixed(2);
      root.dataset.mediaDuration = Number(now.duration || 0).toFixed(2);
      root.dataset.mediaThumbnail = now.hasThumbnail ? "1" : "0";
      root.dataset.mediaApp = String(now.appName || "");
      root.dataset.mediaReason = "";
    } else {
      root.dataset.mediaNow = "none";
      root.dataset.mediaTitle = "";
      root.dataset.mediaArtist = "";
      root.dataset.mediaPosition = "0.00";
      root.dataset.mediaDuration = "0.00";
      root.dataset.mediaThumbnail = "0";
      root.dataset.mediaApp = "";
    }
    sendScene("setMedia", { value: has ? now : null });
    if (!has) {
      if (force || (previous && previous.hasMedia)) {
        sendWeb("media", { event: { op: "status", enabled: false } });
        sendWeb("media", { event: { op: "playback", state: 0 } });
        sendWeb("media", { event: { op: "timeline", position: 0, duration: 0 } });
      }
      return;
    }
    if (force || !previous || !previous.hasMedia) {
      sendWeb("media", { event: { op: "status", enabled: true } });
    }
    if (force || !previous || !previous.hasMedia || previous.title !== now.title || previous.artist !== now.artist
      || previous.album !== now.album || previous.albumArtist !== now.albumArtist) {
      sendWeb("media", {
        event: {
          op: "properties",
          title: now.title,
          artist: now.artist,
          album: now.album,
          albumArtist: now.albumArtist,
        },
      });
    }
    if (force || !previous || !previous.hasMedia || previous.thumbnail !== now.thumbnail) {
      sendWeb("media", {
        event: {
          op: "thumbnail",
          thumbnail: now.thumbnail,
          hasThumbnail: now.hasThumbnail,
          primaryColor: rgb(now.primaryColor),
          secondaryColor: rgb(now.secondaryColor),
          tertiaryColor: rgb(now.tertiaryColor),
          textColor: rgb(now.textColor),
          highContrastColor: rgb(now.highContrastColor),
        },
      });
    }
    if (force || !previous || previous.state !== now.state) {
      sendWeb("media", { event: { op: "playback", state: now.state } });
    }
    sendWeb("media", { event: { op: "timeline", position: now.position, duration: now.duration } });
  };

  /**
   * 网页壁纸是 iframe 重建的：新文档加载后必须补一份完整媒体快照，
   * 否则切换后只能等下一次 1 秒轮询的时间轴事件。
   */
  const pushMediaSnapshot = async () => {
    const frame = webFrame;
    if (!frame) return;
    if (!mediaFlag("mediaNowPlaying") || !origin || !mediaToken) {
      sendWeb("media", { event: { op: "status", enabled: false } });
      sendWeb("media", { event: { op: "playback", state: 0 } });
      sendWeb("media", { event: { op: "timeline", position: 0, duration: 0 } });
      return;
    }
    try {
      const value = await fetchMediaJson(`${origin}/now-playing/${mediaToken}`);
      if (frame !== webFrame) return;
      if (!value || value.ok === false) throw new Error(String((value && value.reason) || "media metadata unavailable"));
      applyNow(value, true);
    } catch {
      if (frame !== webFrame) return;
      applyNow(null, true);
    }
    if (mediaFlag("mediaAudio") && lastAudio.ok) {
      const norm = lastAudio.bands.map((band) => Math.max(0, Math.min(255, Number(band) || 0)) / 255);
      sendWeb("audio", { channels: [[...norm, ...norm]] });
    }
  };

  const tickNow = async (generation) => {
    if (generation !== nowGeneration || !mediaFlag("mediaNowPlaying") || !origin || !mediaToken) return;
    if (nowBackoffUntil > Date.now()) {
      nowTimer = window.setTimeout(() => void tickNow(generation), nowBackoffUntil - Date.now());
      return;
    }
    try {
      const value = await fetchMediaJson(`${origin}/now-playing/${mediaToken}`);
      if (generation !== nowGeneration) return;
      if (!value || value.ok === false) throw new Error(String((value && value.reason) || "media metadata unavailable"));
      applyNow(value);
      nowBackoffUntil = 0;
      nowTimer = window.setTimeout(() => void tickNow(generation), 1000);
    } catch (error) {
      if (generation !== nowGeneration) return;
      applyNow(null);
      root.dataset.mediaNow = "error";
      root.dataset.mediaReason = String((error && error.message) || error);
      nowBackoffUntil = Date.now() + 3000;
      nowTimer = window.setTimeout(() => void tickNow(generation), 3000);
    }
  };

  const startMediaPolling = () => {
    stopMediaPolling();
    if (!origin || !mediaToken) return;
    audioBackoffUntil = 0;
    nowBackoffUntil = 0;
    if (mediaFlag("mediaAudio")) void tickAudio(audioGeneration);
    else {
      root.dataset.mediaAudio = "off";
      pushAudioFrame(EMPTY_BANDS, 0, true);
    }
    if (mediaFlag("mediaNowPlaying")) void tickNow(nowGeneration);
    else {
      applyNow(null);
      root.dataset.mediaNow = "off";
    }
  };

  const mediaControl = async (action) => {
    try {
      const report = await window.hino.request("server.call", { method: "media.control", params: { action } });
      root.dataset.mediaControl = report && report.ok ? "ok" : "error";
      root.dataset.mediaControlReason = String((report && report.reason) || "");
      nowBackoffUntil = 0;
      return report;
    } catch (error) {
      root.dataset.mediaControl = "error";
      root.dataset.mediaControlReason = String((error && error.message) || error);
      return { ok: false, reason: root.dataset.mediaControlReason };
    }
  };

  const makeWeb = (item, prepared) => {
    const frame = document.createElement("iframe");
    frame.title = item.title;
    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("referrerpolicy", "no-referrer");
    webFrame = frame;
    webSession = prepared.session;
    webKey = item.key;
    root.dataset.webSession = webSession;
    root.dataset.webKey = item.key;
    frame.addEventListener("load", () => {
      if (!stage.contains(frame) || webFrame !== frame) return;
      root.dataset.web = "1";
      root.dataset.webReady = "1";
      setState("web");
      sendWeb("paused", { value: config.paused === true });
      sendWeb("volume", { value: volumeValue() });
      sendWeb("fps", { value: fpsValue() });
      void syncWebProps(true);
      void pushMediaSnapshot();
    });
    frame.src = prepared.url;
    commit(frame);
    setState("web", { loading: "1" });
    startPropsPolling();
  };

  const makeScene = (item, prepared) => {
    sceneItem = item;
    sceneKey = item.key;
    sceneSession = prepared.session;
    sceneStatusSignature = "";
    root.dataset.sceneId = item.id;
    root.dataset.sceneKey = item.key;
    root.dataset.sceneSession = sceneSession;
    root.dataset.sceneSource = "pending";
    if (!origin || !prepared.url) {
      showNotice("error", "Scene 实时渲染服务未就绪，请重新启用壁纸插件。");
      reportScene(item, "error", "", "实时渲染服务未就绪", null);
      return;
    }
    setState("scene", { scene: "loading" });
    reportScene(item, "loading", "", "", null);
    const query = new URLSearchParams();
    query.set("key", item.key);
    query.set("session", sceneSession);
    query.set("mediaBase", prepared.mediaBase);
    query.set("fit", sceneFit());
    query.set("fps", String(fpsValue()));
    query.set("volume", String(volumeValue()));
    query.set("paused", config.paused === true ? "1" : "0");
    query.set("progress", prepared.progress);
    query.set("capture", prepared.capture);
    query.set("sources", prepared.sources);
    if (prepared.preview) query.set("preview", prepared.preview);
    if (prepared.fallbackVideo) query.set("fallbackVideo", prepared.fallbackVideo);
    if (prepared.fallbackFrame) query.set("fallbackFrame", prepared.fallbackFrame);
    if (prepared.fallbackCustom) query.set("fallbackCustom", prepared.fallbackCustom);
    const scheme = prepared.schemeColor || item.schemeColor || "";
    if (scheme) query.set("schemeColor", scheme);
    if (prepared.propsDefaults && Object.keys(prepared.propsDefaults).length) {
      query.set("propDefaults", JSON.stringify(prepared.propsDefaults));
    }
    if (prepared.props && Object.keys(prepared.props).length) query.set("props", JSON.stringify(prepared.props));
    sceneApplied = new Set(Object.keys(prepared.props || {}));
    const frame = document.createElement("iframe");
    frame.title = item.title;
    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.addEventListener("load", () => {
      if (!stage.contains(frame) || sceneFrame !== frame) return;
      root.dataset.sceneLoad = "1";
      void syncSceneProps(true);
    });
    sceneFrame = frame;
    frame.src = `${prepared.url}?${query}`;
    commit(frame);
    startPropsPolling();
    armSceneWatchdog();
  };

  const startRetryPolling = () => {
    if (retryTimer) return;
    retryTimer = window.setInterval(() => {
      if (root.dataset.render !== "fallback" && root.dataset.render !== "error") return;
      window
        .hino.request("server.call", { method: "scene.status", params: {} })
        .then((status) => {
          const next = Number(status.retryToken) || 0;
          if (next <= lastRetryToken) return;
          lastRetryToken = next;
          void load(false);
        })
        .catch(() => {});
    }, 2000);
  };

  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.type !== "hino-wallpaper-probe") return;
    // 只接受当前 Scene 帧、当前会话标记的消息；网页壁纸伪造的同名消息一律丢弃。
    if (!sceneFrame || event.source !== sceneFrame.contentWindow) return;
    if (data.session !== sceneSession || data.key !== sceneKey) return;
    if (!data.phase) return;
    armSceneWatchdog();
    root.dataset.sceneState = data.phase;
    root.dataset.sceneFps = String(Number(data.fps) || 0);
    root.dataset.sceneRunning = data.running ? "1" : "0";
    root.dataset.sceneCanvas = `${Number(data.width) || 0}x${Number(data.height) || 0}`;
    root.dataset.sceneError = data.error ? String(data.error) : "";
    if (typeof data.firstFrameMs === "number") root.dataset.sceneFirstFrame = String(data.firstFrameMs);
    if (data.transferNote) root.dataset.sceneTransfer = String(data.transferNote);
    root.dataset.sceneStalled = String(Number(data.stallMs) || 0);
    if (data.phase === "live") {
      const sig = String(data.sig || "0");
      if (sig !== "0" && sig !== sceneSig) {
        sceneSig = sig;
        sceneChanges += 1;
      }
      root.dataset.sceneSig = sig;
      root.dataset.sceneChanges = String(sceneChanges);
      root.dataset.sceneSource = "live";
      if (root.dataset.render !== "scene") setState("scene", { scene: "live" });
      hideNotice();
      reportScene(sceneItem, "live", "live", "", Number(data.firstFrameMs) || null);
      return;
    }
    if (data.phase === "fallback") {
      root.dataset.sceneSig = "0";
      root.dataset.sceneChanges = "0";
      root.dataset.sceneSource = data.source || "pending";
      const label = sourceLabels[data.source] || "回退画面";
      const reason = data.error ? `\n${data.error}` : "";
      if (data.source === "empty") {
        showNotice("error", `Scene 实时渲染失败，且没有可用的回退画面（空态）。${reason}`);
      } else if (data.source) {
        showNotice("fallback", `Scene 实时渲染失败，当前显示：${label}。${reason}`);
      } else {
        showNotice("fallback", `Scene 实时渲染失败，正在准备回退画面…${reason}`);
      }
      reportScene(sceneItem, "fallback", data.source || "", data.error || "", Number(data.firstFrameMs) || null);
      return;
    }
    if (root.dataset.render !== "scene") setState("scene", { scene: "loading" });
    reportScene(sceneItem, "loading", "", "", null);
  });

  const slideSeconds = (item) => {
    const override = Number(config.pictureSlideSeconds);
    if (Number.isFinite(override) && override > 0) return override * 1000;
    return item.slideIntervalMs;
  };

  const restartSlides = () => {
    if (slideTimer) {
      window.clearInterval(slideTimer);
      slideTimer = 0;
    }
    if (!slideItem || config.paused === true || slideList.length <= 1) return;
    const interval = slideSeconds(slideItem);
    if (!interval) return;
    slideTimer = window.setInterval(() => {
      slideIndex = (slideIndex + 1) % slideList.length;
      makeImage(slideItem, slideList[slideIndex]);
      root.dataset.slide = String(slideIndex);
    }, interval);
  };

  const applySceneControls = () => {
    if (!sceneFrame || !sceneFrame.contentWindow) return;
    sceneFrame.contentWindow.postMessage({ type: "hino-scene-cmd", cmd: "setFit", value: sceneFit() }, "*");
    sceneFrame.contentWindow.postMessage({ type: "hino-scene-cmd", cmd: "setVolume", value: volumeValue() }, "*");
    sceneFrame.contentWindow.postMessage(
      { type: "hino-scene-cmd", cmd: config.paused === true ? "pause" : "resume" },
      "*",
    );
    sceneFrame.contentWindow.postMessage({ type: "hino-scene-cmd", cmd: "setFps", value: fpsValue() }, "*");
  };

  const applyWebControls = () => {
    if (!webFrame) return;
    sendWeb("paused", { value: config.paused === true });
    sendWeb("volume", { value: volumeValue() });
    sendWeb("fps", { value: fpsValue() });
    void syncWebProps(true);
  };

  const applyLiveControls = () => {
    applyDim();
    for (const child of stage.children) {
      applyFlip(child);
      if (child.tagName === "IMG") child.style.objectFit = objectFit();
      if (child.tagName === "VIDEO") {
        child.style.objectFit = objectFit();
        child.muted = config.mute !== false;
        child.volume = volumeValue();
        child.playbackRate = rateValue();
        if (config.paused === true) child.pause();
        else if (child.readyState >= 2) child.play().catch(() => {});
      }
    }
    if (root.dataset.render === "scene") applySceneControls();
    if (root.dataset.render === "web") applyWebControls();
    if (slideItem) restartSlides();
  };

  const rotationKeys = () =>
    String(config.rotationIds || "")
      .split(",")
      .map((key) => key.trim())
      .filter(Boolean);

  const hiddenKeys = () =>
    new Set(
      String(config.hiddenIds || "")
        .split(",")
        .map((key) => key.trim())
        .filter(Boolean),
    );

  /** 轮播候选 = 列表内、当前清单存在、受支持且未被隐藏的壁纸。 */
  const rotationCandidates = () => {
    const hidden = hiddenKeys();
    return rotationKeys().filter((key) => {
      const item = inventory && inventory.items.find((entry) => entry.key === key);
      return item && item.supported && !hidden.has(key);
    });
  };

  const nextRotationKey = () => {
    const candidates = rotationCandidates();
    if (!candidates.length) return "";
    const current = String(config.selected || "");
    if (String(config.rotationOrder || "sequence") === "random") {
      const others = candidates.filter((key) => key !== current);
      if (!others.length) return candidates[0];
      return others[Math.floor(Math.random() * others.length)];
    }
    const index = candidates.indexOf(current);
    return candidates[(index + 1) % candidates.length];
  };

  const rotateNext = async () => {
    const next = nextRotationKey();
    if (!next) {
      root.dataset.rotation = "empty";
      return "";
    }
    root.dataset.rotation = "pending";
    await window.hino.request("config.save", { values: { selected: next } });
    root.dataset.rotation = "ok";
    root.dataset.rotationKey = next;
    root.dataset.rotationAt = String(Date.now());
    return next;
  };

  const scheduleRotation = () => {
    const signature = [
      config.rotationEnabled === true ? "1" : "0",
      config.rotationInterval,
      config.rotationIds,
      config.rotationOrder,
      config.hiddenIds,
    ].join("|");
    if (signature === rotationSignature) return;
    rotationSignature = signature;
    if (rotationTimer) {
      window.clearInterval(rotationTimer);
      rotationTimer = 0;
    }
    const enabled = config.rotationEnabled === true;
    root.dataset.rotation = enabled ? "on" : "off";
    if (!enabled) return;
    const minutes = Number(config.rotationInterval);
    const interval = (Number.isFinite(minutes) && minutes > 0 ? minutes : 30) * 60000;
    rotationTimer = window.setInterval(() => {
      void rotateNext().catch((error) => {
        root.dataset.rotation = "error";
        root.dataset.rotationError = String((error && error.message) || error);
      });
    }, interval);
  };

  const render = async () => {
    const sequence = ++renderSequence;
    clearStage({ keepNodes: true });
    const dropStage = () => {
      for (const child of [...stage.children]) disposeChild(child);
    };
    applyDim();
    if (!inventory) {
      dropStage();
      setState("loading");
      return;
    }
    const selected = String(config.selected || "");
    if (!selected) {
      dropStage();
      releaseRender(sequence);
      showNotice("empty", "尚未选择壁纸。打开设置中的「壁纸引擎」选择一张壁纸。");
      return;
    }
    const item = inventory.items.find((entry) => entry.key === selected);
    if (!item) {
      dropStage();
      releaseRender(sequence);
      showNotice("error", "已选择的壁纸不在当前库中，请重新选择。");
      return;
    }
    if (!item.supported) {
      dropStage();
      releaseRender(sequence);
      showNotice("unsupported", `${item.title}\n${item.unsupportedReason || "此类型暂不支持。"}`);
      return;
    }
    let prepared;
    try {
      prepared = await window.hino.request("server.call", {
        method: "media.prepare",
        params: { key: item.key, instance: renderInstance, seq: sequence },
      });
    } catch (error) {
      if (sequence !== renderSequence) return;
      dropStage();
      showNotice("error", `壁纸准备失败：${String((error && error.message) || error)}`);
      return;
    }
    if (sequence !== renderSequence) return;
    if (prepared && prepared.stale === true) return;
    hideNotice();
    if (item.type === "image") {
      slideItem = item;
      slideList = item.slides && item.slides.length ? item.slides : [item.file];
      slideIndex = 0;
      makeImage(item, slideList[0]);
      root.dataset.slides = String(slideList.length);
      root.dataset.slide = "0";
      restartSlides();
      return;
    }
    if (item.type === "video") {
      makeVideo(item);
      return;
    }
    if (item.type === "web") {
      makeWeb(item, prepared);
      return;
    }
    if (item.type === "scene") {
      makeScene(item, prepared);
      return;
    }
    showNotice("unsupported", `${item.title}\n${item.unsupportedReason || "此类型暂不支持。"}`);
  };

  const load = async (force) => {
    const sequence = ++loadSequence;
    try {
      const list = await window.hino.request("server.call", {
        method: "wallpapers.list",
        params: force ? { force: true } : {},
      });
      if (sequence !== loadSequence) return;
      inventory = list;
      root.dataset.items = String(list.items?.length ?? 0);
      if (!origin) {
        const mediaInfo = await window.hino.request("server.call", {
          method: "media.origin",
          params: {},
        });
        if (sequence !== loadSequence) return;
        origin = String(mediaInfo.origin || "");
        token = String(mediaInfo.token || "");
        mediaToken = String(mediaInfo.mediaToken || "");
        root.dataset.media = origin.startsWith("http://127.0.0.1:") ? "loopback" : "other";
        const status = await window.hino.request("server.call", { method: "scene.status", params: {} });
        if (sequence !== loadSequence) return;
        lastRetryToken = Number(status.retryToken) || 0;
        startRetryPolling();
        startMediaPolling();
      }
      await render();
    } catch (error) {
      if (sequence !== loadSequence) return;
      showNotice("error", `壁纸后台不可用：${String((error && error.message) || error)}`);
    }
  };

  window.hino.on((message) => {
    if (message.type === "init") {
      root.dataset.init = "1";
      config = message.payload.config || {};
      scheduleRotation();
      void load();
      return;
    }
    if (message.type === "config") {
      const next = message.payload || {};
      const previous = config;
      config = next;
      applyDim();
      scheduleRotation();
      const libraryChanged =
        previous.selected !== next.selected || previous.extraRoots !== next.extraRoots;
      startMediaPolling();
      if (libraryChanged) {
        void load();
        return;
      }
      applyLiveControls();
    }
  });

  window.addEventListener("message", (event) => {
    const data = event.data || {};
    if (data.type !== "hino-wallpaper-media-control") return;
    // 只接受当前 Scene 文档的控制消息：Web 壁纸、后台页自身与已失效的旧 Scene 都不能下发控制。
    if (!sceneFrame || event.source !== sceneFrame.contentWindow) return;
    if (String(data.key || "") !== sceneKey || String(data.session || "") !== sceneSession) return;
    void mediaControl(String(data.action || ""));
  });

  // 供验收探针与后续真实音频/指针来源复用的固定投递面（不指向任何宿主 DOM）。
  window.__hinoWeb = {
    pushAudio(channels) {
      return sendWeb("audio", { channels });
    },
    pushPointer(u, v, buttons, mods) {
      return sendWeb("pointer", { u, v, buttons, mods });
    },
    applyProps(props) {
      return sendWeb("props", { props });
    },
    rotateNext() {
      return rotateNext();
    },
    mediaControl(action) {
      return mediaControl(String(action || ""));
    },
    mediaState() {
      return {
        audio: lastAudio,
        now: lastNow,
        audioStatus: root.dataset.mediaAudio || "",
        audioReason: root.dataset.mediaAudioReason || "",
        nowStatus: root.dataset.mediaNow || "",
        nowReason: root.dataset.mediaReason || "",
        title: root.dataset.mediaTitle || "",
        artist: root.dataset.mediaArtist || "",
        thumbnail: root.dataset.mediaThumbnail || "0",
        app: root.dataset.mediaApp || "",
        control: root.dataset.mediaControl || "",
      };
    },
    state() {
      return {
        render: root.dataset.render || "",
        webReady: Boolean(webFrame && webFrame.contentWindow),
        webSession,
        webKey,
        propsVersion: webPropsVersion,
        scenePropsVersion,
        sceneSession,
        sceneKey,
        paused: config.paused === true,
        rotation: root.dataset.rotation || "",
        rotationKey: root.dataset.rotationKey || "",
        mediaAudio: root.dataset.mediaAudio || "",
        mediaNow: root.dataset.mediaNow || "",
        mediaTitle: root.dataset.mediaTitle || "",
      };
    },
  };

  window.addEventListener("pagehide", () => {
    stopMediaPolling();
    if (rotationTimer) {
      window.clearInterval(rotationTimer);
      rotationTimer = 0;
    }
    window.hino
      .request("server.call", { method: "media.release", params: { final: true } })
      .catch(() => {});
  });

  window.hino.ready();
})();
