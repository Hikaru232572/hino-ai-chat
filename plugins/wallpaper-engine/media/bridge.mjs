/**
 * Hino 壁纸插件的系统媒体桥进程管理（Windows）。
 *
 * 运行件：固定上游 oneincase/media-bridge v0.1.5（win32-x64，MIT），随包内置在
 * `media/bin/media-bridge.exe`。它提供 GSMTC（正在播放/封面/控制）与 WASAPI loopback
 * （系统输出 64 段频谱）。本模块只做 NDJSON 子进程守护、快照归一与生命周期，
 * 音频采集、会话读取都在 bridge 内完成。
 *
 * 缺失/失败行为：不静默伪造。返回 ok:false 与明确 reason；壁纸画面继续按无音频/无媒体运行。
 */
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, statSync } from "node:fs";
import path from "node:path";

export const BANDS = 64;
const RPC_TIMEOUT_MS = 10000;
const START_BACKOFF_MS = 10000;
const RESTART_BACKOFF_MS = 5000;
const EMPTY_BANDS = new Array(BANDS).fill(0);
const EMPTY_COLORS = () => ({ x: 0, y: 0, z: 0 });

function stateCode(value) {
  if (value === "playing") return 1;
  if (value === "paused") return 2;
  return 0;
}

function normalizeLyrics(raw) {
  if (!raw || !Array.isArray(raw.lines) || !raw.lines.length) return [];
  const offset = Number(raw.offsetMs) || 0;
  const out = [];
  for (const line of raw.lines) {
    const value = line && line.tMs;
    if (value === null || value === undefined || typeof value === "boolean" || typeof value === "object") continue;
    const ms = Number(value);
    if (!Number.isFinite(ms)) continue;
    out.push([Math.max(0, (ms + offset) / 1000), String(line.text == null ? "" : line.text)]);
  }
  return out;
}

export function createMediaBridge({ pluginRoot, dataDir, log = () => {} }) {
  const binPath = path.join(pluginRoot, "media", "bin", "media-bridge.exe");
  const cacheDir = dataDir ? path.join(dataDir, "media") : "";
  let child = null;
  let booted = false;
  let starting = null;
  let bootEpoch = 0;
  let seq = 0;
  let stdoutBuf = "";
  const pending = new Map();
  let startedAt = 0;
  let lastStartFailure = 0;
  let lastExitAt = 0;
  let lastError = "";
  let missingReported = false;
  let echo = [];
  let info = null;
  const want = { audio: true, metadata: true, online: false };
  const applied = { audio: null, online: null };
  let spectrum = { bands: EMPTY_BANDS, level: 0, silent: true, at: 0 };
  let nowRaw = null;
  let nowAt = 0;
  let artwork = { path: "", mime: "", version: "" };

  const enabled = () => want.audio || want.metadata;

  function logLine(message) {
    echo.push(message);
    if (echo.length > 8) echo.shift();
    log(`media-bridge: ${message}`);
  }

  function killStale(proc) {
    try {
      proc.kill();
    } catch {
      /* 已退出 */
    }
  }

  /**
   * 只允许当前子进程触发清理。旧进程在重启后迟到的 exit/error 事件必须被忽略，
   * 否则会误停新桥并把新桥的待处理请求一起拒绝。
   */
  function takeChild(reason, proc) {
    if (proc && child !== proc) {
      killStale(proc);
      return;
    }
    if (!child) return;
    try {
      child.stdin?.end();
    } catch {
      /* 已关闭 */
    }
    try {
      child.kill();
    } catch {
      /* 已退出 */
    }
    child = null;
    booted = false;
    starting = null;
    info = null;
    lastExitAt = Date.now();
    lastError = reason;
    for (const [, entry] of pending) {
      clearTimeout(entry.timer);
      entry.reject(new Error(reason));
    }
    pending.clear();
    stdoutBuf = "";
  }

  function handleLine(raw) {
    let message;
    try {
      message = JSON.parse(raw);
    } catch {
      logLine(`非 JSON 输出：${raw.slice(0, 120)}`);
      return;
    }
    if (message.event) {
      applyEvent(message.event, message);
      return;
    }
    if (typeof message.id !== "number") return;
    const entry = pending.get(message.id);
    if (!entry) return;
    pending.delete(message.id);
    clearTimeout(entry.timer);
    if (message.error) entry.reject(new Error(String(message.error.message || message.error)));
    else entry.resolve(message.result);
  }

  function applyEvent(name, message) {
    if (name === "spectrum") {
      const frame = message.frame || message.data || message;
      const bands = Array.isArray(frame.bands) && frame.bands.length >= BANDS ? frame.bands.slice(0, BANDS) : EMPTY_BANDS;
      spectrum = {
        bands: bands.map((value) => Math.max(0, Math.min(255, Number(value) || 0))),
        level: Math.max(0, Math.min(1, Number(frame.level) || 0)),
        silent: frame.silent === true,
        at: Date.now(),
      };
      return;
    }
    if (name === "track" && message.now) {
      nowRaw = message.now;
      nowAt = Date.now();
      artwork.path = String((message.now.track && message.now.track.artwork && message.now.track.artwork.path) || "");
      artwork.mime = String((message.now.track && message.now.track.artwork && message.now.track.artwork.mime) || "");
      artwork.version = "";
      return;
    }
  }

  function call(method, params = {}, timeout = RPC_TIMEOUT_MS) {
    if (!child) return Promise.reject(new Error(lastError || "media-bridge 未启动"));
    const id = ++seq;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`media-bridge ${method} 超时`));
      }, timeout);
      pending.set(id, { resolve, reject, timer });
      try {
        child.stdin.write(`${JSON.stringify({ id, method, params })}\n`);
      } catch (error) {
        clearedReject(error);
      }
      function clearedReject(error) {
        if (!pending.has(id)) return;
        pending.delete(id);
        clearTimeout(timer);
        reject(error);
      }
    });
  }

  async function boot() {
    if (!enabled()) {
      lastError = "media_disabled";
      return false;
    }
    if (!existsSync(binPath)) {
      lastError = "media_bridge_missing";
      if (!missingReported) {
        missingReported = true;
        log(`媒体桥缺失：${binPath}`);
      }
      return false;
    }
    if (!cacheDir) {
      lastError = "media_data_dir_missing";
      return false;
    }
    mkdirSync(cacheDir, { recursive: true });
    applyArgs();
    const epoch = ++bootEpoch;
    const proc = spawn(binPath, [
      "serve",
      "--cache-dir", cacheDir,
      "--poll-ms", "1000",
      "--idle-poll-ms", "2000",
      ...(applied.audio ? [] : ["--no-audio"]),
      ...(applied.online ? ["--online"] : ["--no-online"]),
    ], {
      windowsHide: true,
      stdio: ["pipe", "pipe", "pipe"],
    });
    child = proc;
    startedAt = Date.now();
    const stale = () => epoch !== bootEpoch || child !== proc;
    // 只有 stop()/新启动推进 epoch 才算“被取消”；进程自行退出不算，仍需记录启动失败。
    const canceled = () => epoch !== bootEpoch;
    proc.stdout.setEncoding("utf8");
    proc.stderr.setEncoding("utf8");
    proc.stdout.on("data", (chunk) => {
      if (stale()) return;
      stdoutBuf += chunk;
      let index;
      while ((index = stdoutBuf.indexOf("\n")) >= 0) {
        const line = stdoutBuf.slice(0, index).trim();
        stdoutBuf = stdoutBuf.slice(index + 1);
        if (line) handleLine(line);
      }
    });
    proc.stderr.on("data", (chunk) => {
      if (stale()) return;
      const text = String(chunk).trim();
      if (text) logLine(`stderr: ${text.slice(-200)}`);
    });
    proc.on("error", (error) => {
      takeChild(`启动失败：${error && error.message ? error.message : error}`, proc);
    });
    proc.on("exit", (code) => {
      takeChild(`bridge 退出（${code}）`, proc);
    });
    try {
      const hello = await call("hello", {}, 12000);
      if (stale()) {
        killStale(proc);
        return false;
      }
      info = {
        version: String(hello.version || ""),
        protocol: Number(hello.protocol) || 0,
        platform: String(hello.platform || ""),
        arch: String(hello.arch || ""),
        provider: String(hello.provider || ""),
        features: Array.isArray(hello.features) ? hello.features : [],
        pid: Number(hello.pid) || 0,
      };
      await call("subscribe", { events: ["track", "playback", "artwork", "lyrics", "status", "spectrum"], intervalMs: 50 });
      if (stale()) {
        killStale(proc);
        return false;
      }
      await call("now", { interpolate: false }).then((value) => {
        nowRaw = value;
        nowAt = Date.now();
        const art = value && value.track && value.track.artwork;
        if (art) {
          artwork.path = String(art.path || "");
          artwork.mime = String(art.mime || "");
        }
      }).catch(() => {});
      if (stale()) {
        killStale(proc);
        return false;
      }
      booted = true;
      lastError = "";
      lastStartFailure = 0;
      log(`媒体桥已就绪 ${info.version}（pid ${info.pid}）`);
      return true;
    } catch (error) {
      // 启动中被 stop() 取消（epoch 已变）不算启动失败：旧启动不得给新桥留下退避窗口。
      // 子进程自行退出仍走 takeChild，保留真实启动失败的 10s 退避。
      if (canceled()) {
        killStale(proc);
        return false;
      }
      takeChild(`媒体桥启动失败：${String((error && error.message) || error)}`, proc);
      lastStartFailure = Date.now();
      return false;
    }
  }

  function applyArgs() {
    applied.audio = want.audio;
    // 元数据关闭时不带 --online：在线歌词查询必须停止，即使设置里仍保留开关记忆。
    applied.online = want.online && want.metadata;
  }

  async function ensure() {
    if (!enabled()) return false;
    if (booted && child) return true;
    if (starting) return starting;
    const now = Date.now();
    const wait = child ? RESTART_BACKOFF_MS : lastExitAt ? RESTART_BACKOFF_MS : 0;
    // lastStartFailure 只在启动真正失败后写入；启动中被取消不占退避窗口。
    if (lastStartFailure && now - lastStartFailure < START_BACKOFF_MS) return false;
    if (lastExitAt && now - lastExitAt < wait) return false;
    const attempt = boot()
      .catch((error) => {
        if (!child) lastError = String((error && error.message) || error);
        return false;
      })
      .finally(() => {
        // 只清自己的句柄：旧启动被取消后迟到，不能抹掉新启动的 starting。
        if (starting === attempt) starting = null;
      });
    starting = attempt;
    return starting;
  }

  async function reconfigure(next = {}) {
    const audio = next.audio !== false;
    const metadata = next.metadata !== false;
    const online = next.online === true;
    const wasEnabled = enabled();
    want.audio = audio;
    want.metadata = metadata;
    want.online = online;
    if (!metadata) {
      nowRaw = null;
      nowAt = 0;
      artwork = { path: "", mime: "", version: "" };
    }
    if (wasEnabled && !enabled()) {
      stop();
      return;
    }
    // 只关闭“正在播放与封面”时保留桥进程：频谱继续输出，元数据在包装层立即失效。
    // 只有音频采集开关或有效在线歌词开关变化才需要换进程参数。
    const effectiveOnline = online && metadata;
    if (audio !== applied.audio || effectiveOnline !== applied.online) stop();
  }

  function stop() {
    bootEpoch += 1;
    // 主动停止不是启动失败：清掉启动尝试时间戳，重开时立即启动，不等 10s 退避。
    lastStartFailure = 0;
    if (!child) {
      booted = false;
      info = null;
      return;
    }
    const proc = child;
    try {
      call("shutdown", {}, 2000).catch(() => {});
    } catch {
      /* 已退出 */
    }
    child = null;
    booted = false;
    starting = null;
    info = null;
    for (const [, entry] of pending) {
      clearTimeout(entry.timer);
      entry.reject(new Error("媒体桥已停止"));
    }
    pending.clear();
    try {
      proc.kill();
    } catch {
      /* 已退出 */
    }
    lastExitAt = 0;
    lastError = "media_stopped";
    spectrum = { bands: EMPTY_BANDS, level: 0, silent: true, at: 0 };
    nowRaw = null;
    nowAt = 0;
    echo = [];
  }

  async function spectrumNow() {
    const ready = await ensure();
    if (!ready) {
      return { ok: false, reason: lastError || "media_unavailable", bands: EMPTY_BANDS, level: 0, silent: true, at: 0 };
    }
    try {
      const value = await call("spectrum", {});
      const bands = Array.isArray(value && value.bands) ? value.bands : EMPTY_BANDS;
      spectrum = {
        bands: bands.slice(0, BANDS).map((entry) => Math.max(0, Math.min(255, Number(entry) || 0))),
        level: Math.max(0, Math.min(1, Number(value && value.level) || 0)),
        silent: Boolean(value && value.silent),
        at: Date.now(),
      };
    } catch {
      /* 事件会继续刷新；本次失败沿用上一帧 */
    }
    return { ok: true, ...spectrum };
  }

  function artworkVersion() {
    if (!artwork.path || !existsSync(artwork.path)) return "";
    if (artwork.version) return artwork.version;
    try {
      const stat = statSync(artwork.path);
      artwork.version = `${Math.round(stat.mtimeMs)}-${stat.size}`;
      return artwork.version;
    } catch {
      return "";
    }
  }

  function artworkFile() {
    // 关闭“正在播放与封面”后封面立即不可用，即使桥进程仍在为频谱运行。
    if (!want.metadata) return null;
    if (!artwork.path || !existsSync(artwork.path)) return null;
    return { path: artwork.path, mime: artwork.mime || "image/png" };
  }

  async function nowPlaying() {
    if (!want.metadata) {
      return emptyNow();
    }
    const ready = await ensure();
    if (!ready) return { ...emptyNow(), ok: false, reason: lastError || "media_unavailable" };
    let value = nowRaw;
    if (!value || Date.now() - nowAt > 2000) {
      try {
        value = await call("now", { interpolate: true });
        nowRaw = value;
        nowAt = Date.now();
        const art = value && value.track && value.track.artwork;
        if (art) {
          artwork.path = String(art.path || "");
          artwork.mime = String(art.mime || "");
          artwork.dataUrl = "";
        }
      } catch (error) {
        lastError = String((error && error.message) || error);
        return emptyNow();
      }
    }
    if (!value || !value.hasMedia) return emptyNow();
    const track = value.track || {};
    const playback = value.playback || {};
    const thumbnailVersion = artworkVersion();
    const hasThumbnail = Boolean(thumbnailVersion);
    const lyrics = normalizeLyrics(track.lyrics);
    const durationMs = Number(playback.durationMs) || Number(track.durationMs) || 0;
    return {
      ok: true,
      hasMedia: true,
      state: stateCode(playback.state),
      title: String(track.title || ""),
      artist: String(track.artist || ""),
      album: String(track.album || ""),
      albumArtist: String(track.albumArtist || ""),
      position: Math.max(0, Number(playback.positionMs) || 0) / 1000,
      duration: Math.max(0, durationMs) / 1000,
      trackIndex: 0,
      hasThumbnail,
      thumbnail: "",
      thumbnailVersion,
      primaryColor: EMPTY_COLORS(),
      secondaryColor: EMPTY_COLORS(),
      tertiaryColor: EMPTY_COLORS(),
      textColor: { x: 1, y: 1, z: 1 },
      highContrastColor: { x: 1, y: 1, z: 1 },
      lyrics,
      lyricIndex: -1,
      lyricLine: "",
      appName: String(track.source && track.source.appName ? track.source.appName : ""),
      capabilities: value.capabilities || null,
    };
  }

  function emptyNow() {
    return {
      ok: true,
      hasMedia: false,
      state: 0,
      title: "",
      artist: "",
      album: "",
      albumArtist: "",
      position: 0,
      duration: 0,
      trackIndex: -1,
      hasThumbnail: false,
      thumbnail: "",
      thumbnailVersion: "",
      primaryColor: EMPTY_COLORS(),
      secondaryColor: EMPTY_COLORS(),
      tertiaryColor: EMPTY_COLORS(),
      textColor: { x: 1, y: 1, z: 1 },
      highContrastColor: { x: 1, y: 1, z: 1 },
      lyrics: [],
      lyricIndex: -1,
      lyricLine: "",
      appName: "",
      capabilities: null,
    };
  }

  async function control(action) {
    // 关闭“正在播放与封面”后反向控制必须立即失败，不等待握手，也不因此启动桥。
    if (!want.metadata) return { ok: false, reason: "media_metadata_disabled" };
    const ready = await ensure();
    if (!ready) return { ok: false, reason: lastError || "media_unavailable" };
    try {
      const report = await call("control", { action }, 5000);
      if (report && report.now) {
        nowRaw = report.now;
        nowAt = Date.now();
      }
      return { ok: true, action, applied: Boolean(report && report.outcome && report.outcome.applied) };
    } catch (error) {
      lastError = String((error && error.message) || error);
      return { ok: false, reason: lastError };
    }
  }

  async function status() {
    const ready = await ensure();
    return {
      ok: ready,
      enabled: enabled(),
      audio: want.audio,
      metadata: want.metadata,
      online: want.online,
      booted,
      missing: lastError === "media_bridge_missing",
      reason: lastError || "",
      binary: { path: binPath, bytes: existsSync(binPath) ? statSync(binPath).size : 0 },
      bridge: info,
      sources: ready ? await call("status", {}).then((value) => value.sources || []).catch(() => []) : [],
      stderr: echo.slice(-4),
    };
  }

  return {
    enabled,
    ensure,
    reconfigure,
    stop,
    spectrum: spectrumNow,
    nowPlaying,
    artworkFile,
    control,
    status,
    get running() {
      return booted;
    },
    get pid() {
      return info ? info.pid : 0;
    },
  };
}
