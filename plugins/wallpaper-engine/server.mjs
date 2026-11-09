/**
 * Hino 壁纸引擎插件后台。
 *
 * 移植自 dsh-plugin-wallpaper-engine 1.4.2（提交 17f659a）：
 *  · 目录发现：Steam libraryfolders.vdf → workshop/content/431960，以及 WE 安装根的
 *    projects/myprojects、defaultprojects；
 *  · project.json 解析：type/file/preset/幻灯片/preview/主题色；
 *  · 媒体服务：独立 loopback HTTP + Range + 每次运行 token，替代 DSH webserver。
 *
 * 与上游差异（有意）：不注册 DSH 路由、不注入 React、不捆绑 WebWallGL；
 * Scene / Application 只返回明确的“不支持”说明，不以静态预览冒充。
 *
 * 协议：stdin/stdout 逐行 JSON-RPC 2.0，由 Hino 插件运行时启动与转发。
 */
import { createInterface } from "node:readline";
import { createServer } from "node:http";
import { createReadStream, createWriteStream } from "node:fs";
import { mkdir, readFile, readdir, realpath, rename, rm, stat, unlink, writeFile } from "node:fs/promises";
import { pipeline } from "node:stream/promises";
import { execFile } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { basename, dirname, extname, isAbsolute, join, normalize, relative, resolve, sep } from "node:path";
import { extractSceneVideoFromDir, extractSceneVideoFromPkgFile, probeSceneVideoFromPkgFile } from "./vendor/scene-pkg/scene-manifest.mjs";
import { entryDirPrefix, filterKnownOverrides, parseUserPropDefs, validateOverride } from "./web/we-props.mjs";
import { focusGuardSource } from "./web/focus-guard.mjs";
import { createMediaBridge } from "./media/bridge.mjs";

const WE_APPID = "431960";
const KINDS = ["scene", "video", "web", "image", "application"];
// Scene 实况渲染页只从这份白名单出文件：渲染页、渲染脚本与内置引擎。
const LIVE_FILES = new Map([
  ["index.html", ["scene/index.html", "text/html; charset=utf-8"]],
  ["renderer.js", ["scene/renderer.js", "text/javascript; charset=utf-8"]],
  ["engine/webwallgl.global.min.js", ["vendor/webwallgl/webwallgl.global.min.js", "text/javascript; charset=utf-8"]],
]);
const IMAGE_EXT_RE = /\.(jpe?g|png|webp|gif|bmp|avif)$/i;
// 回退画面与抓帧只接受位图；上限用于防止异常请求把超大文件写进数据目录。
const MAX_FRAME_BYTES = 24 * 1024 * 1024;
const CUSTOM_IMAGE = new Map([
  ["image/png", ".png"],
  ["image/jpeg", ".jpg"],
  ["image/webp", ".webp"],
]);
// 自定义壁纸导入：按真实文件头类型收口，图片与视频分别设置大小上限。
const IMPORT_IMAGE = new Map([
  ["image/png", ".png"],
  ["image/jpeg", ".jpg"],
  ["image/webp", ".webp"],
  ["image/gif", ".gif"],
]);
const IMPORT_VIDEO = new Map([
  ["video/mp4", ".mp4"],
  ["video/webm", ".webm"],
]);
const MAX_IMPORT_IMAGE = 32 * 1024 * 1024;
const MAX_IMPORT_VIDEO = 512 * 1024 * 1024;
const IMPORT_ID_RE = /^[a-z0-9][a-z0-9-]{7,39}$/;
const PACKAGE_VERSION = "1.8.1";
const USER_DATA_VERSION = 2;
const TRANSFER_LOG_MAX = 24;
const SCENE_STATES = new Set(["loading", "live", "fallback", "error"]);
const SLIDE_SWITCH_MS = { 1: 60000, 2: 300000, 3: 600000, 4: 1800000, 5: 3600000 };
const SLIDE_MAX = 2000;
const SLIDE_MAX_DEPTH = 3;
// 宿主把插件后台的工作目录设为已安装版本目录（PLUGIN_SPEC 第 9 节）。
const PLUGIN_ROOT = process.cwd();
const STEAM_PROBE_DIRS = [
  "C:\\Program Files (x86)\\Steam",
  "C:\\Program Files\\Steam",
  "D:\\Steam",
  "D:\\SteamLibrary",
  "E:\\SteamLibrary",
];
const WE_INSTALL_MARKERS = [
  "wallpaper32.exe",
  "wallpaper64.exe",
  join("distribution", "wallpaper32.exe"),
  join("distribution", "wallpaper64.exe"),
  join("distribution", "version.json"),
];

let config = {};
let dataDir = "";
let cachedList = null;
let pendingDirs = null;
let media = null;
let mediaBridge = null;

function mediaFlags(source = config) {
  return {
    audio: source.mediaAudio !== false,
    metadata: source.mediaNowPlaying !== false,
    online: source.mediaLyricsOnline === true,
  };
}

function ensureMediaBridge() {
  if (!mediaBridge) {
    mediaBridge = createMediaBridge({ pluginRoot: PLUGIN_ROOT, dataDir, log });
    mediaBridge.reconfigure(mediaFlags());
  }
  return mediaBridge;
}
let sceneStatus = { key: "", state: "idle", source: "", error: "", firstFrameMs: null, at: 0 };
let sceneStatusVersion = 0;
let retryToken = 0;
let retryAt = 0;
// 能力令牌：surface=可信插件页（任意工程只读），scene=当前 Scene（本工程只读+抓帧），
// web=当前网页壁纸（本工程只读），import=可信设置页导入（本工程自定义画面写）。
const capabilities = new Map();
// 封面令牌：只用于网页壁纸收到的封面 URL，不能访问频谱与正在播放。
const coverToken = issueCapability("cover", "");
let activeScene = null;
// 渲染租约：客户端每次渲染带单调序号；旧序号只能被忽略，不能撤销新序号已签发的授权。
let renderLease = { instance: "", seq: 0 };
let propsVersion = 0;
const userProps = new Map();
let webShimSource = null;
let webBridgeSource = null;
const transfers = [];
const latestTransfer = new Map();
const videoPresence = new Map();
// 分段上传会话：只保存到插件数据目录的临时文件，中断或取消时清理。
const uploads = new Map();

function send(value) {
  process.stdout.write(`${JSON.stringify(value)}\n`);
}

function log(message) {
  send({ jsonrpc: "2.0", method: "log", params: { message: String(message) } });
}

function startMediaServer() {
  if (media) return Promise.resolve(media);
  const server = createServer((request, response) => {
    void serveMedia(request, response).catch((error) => {
      if (response.destroyed) return;
      log(`media: ${error.message}`);
      if (!response.headersSent) response.writeHead(500, { "Content-Type": "text/plain" });
      response.end("media error");
    });
  });
  return new Promise((resolvePromise, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      media = {
        server,
        origin: `http://127.0.0.1:${server.address().port}`,
        dirs: new Map(),
      };
      resolvePromise(media);
    });
  });
}

function mimeFor(file) {
  switch (extname(file).toLowerCase()) {
    case ".html": case ".htm": return "text/html; charset=utf-8";
    case ".js": case ".mjs": return "text/javascript; charset=utf-8";
    case ".css": return "text/css; charset=utf-8";
    case ".json": return "application/json";
    case ".svg": return "image/svg+xml";
    case ".png": return "image/png";
    case ".jpg": case ".jpeg": return "image/jpeg";
    case ".webp": return "image/webp";
    case ".gif": return "image/gif";
    case ".bmp": return "image/bmp";
    case ".avif": return "image/avif";
    case ".mp4": return "video/mp4";
    case ".webm": return "video/webm";
    case ".mkv": return "video/x-matroska";
    case ".mov": return "video/quicktime";
    case ".mp3": return "audio/mpeg";
    case ".ogg": case ".oga": return "audio/ogg";
    case ".wav": return "audio/wav";
    case ".woff": return "font/woff";
    case ".woff2": return "font/woff2";
    case ".ttf": return "font/ttf";
    case ".otf": return "font/otf";
    default: return "application/octet-stream";
  }
}

function addCors(headers) {
  headers["Access-Control-Allow-Origin"] = "*";
  headers["Access-Control-Allow-Headers"] = "range, content-type, x-requested-with";
  headers["Access-Control-Allow-Methods"] = "GET, HEAD, POST, OPTIONS";
  headers["Access-Control-Expose-Headers"] = "content-length, content-range, accept-ranges";
  headers["Cross-Origin-Resource-Policy"] = "cross-origin";
  headers["Cache-Control"] = "no-cache";
}

/** Scene 实况渲染页：只发白名单文件，全部从插件包内读取（不依赖外部路径）。 */
async function serveLive(request, response, relPath) {
  const method = (request.method || "GET").toUpperCase();
  if (method !== "GET" && method !== "HEAD") {
    response.writeHead(405, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("live: 只支持 GET/HEAD");
    return;
  }
  const entry = LIVE_FILES.get(relPath);
  if (!entry) {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end(`live: 未知资源 ${relPath}`);
    return;
  }
  const file = resolve(PLUGIN_ROOT, entry[0]);
  let info;
  try {
    info = await stat(file);
    if (!info.isFile()) throw new Error("not a file");
  } catch {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end(`live: 包内缺少 ${entry[0]}`);
    return;
  }
  const headers = { "Content-Type": entry[1], "Referrer-Policy": "no-referrer" };
  addCors(headers);
  headers["Cache-Control"] = relPath === "index.html" ? "no-store" : "no-cache";
  const etag = `W/"${info.size.toString(16)}-${Math.round(info.mtimeMs).toString(16)}"`;
  headers.ETag = etag;
  if (relPath !== "index.html" && request.headers["if-none-match"] === etag) {
    response.writeHead(304, headers);
    response.end();
    return;
  }
  headers["Content-Length"] = String(info.size);
  response.writeHead(200, headers);
  if (method === "HEAD") {
    response.end();
    return;
  }
  await pipeline(createReadStream(file), response);
}

function issueCapability(role, key) {
  const token = randomBytes(16).toString("hex");
  capabilities.set(token, { role, key: String(key || "") });
  return token;
}

/**
 * 切换壁纸时吊销渲染能力：旧网页/旧 Scene 的 URL 立即失效。
 * import 能力属于设置页的上传会话，切换壁纸（含轮播）不能打断正在进行的导入。
 */
function revokeRenderCapabilities() {
  for (const [token, cap] of capabilities) {
    if (cap.role === "scene" || cap.role === "web") capabilities.delete(token);
  }
  activeScene = null;
}

/**
 * 接受渲染租约。同一实例内只接受更大的序号；旧请求即使后到也不能撤销新授权。
 * 不同实例（背景页重载）视为新租约，可清理上一实例遗留的令牌。
 */
function claimRenderLease(instance, seq, allowEqual = false) {
  const id = String(instance || "");
  const value = Number(seq) || 0;
  if (!id) return true;
  if (id !== renderLease.instance) {
    renderLease = { instance: id, seq: value };
    return true;
  }
  if (allowEqual ? value < renderLease.seq : value <= renderLease.seq) return false;
  renderLease.seq = value;
  return true;
}

function capabilityAllows(cap, roles, key) {
  if (!cap || !roles.includes(cap.role)) return false;
  return cap.role === "surface" || !key || cap.key === key;
}

function denyMedia(response, status, text) {
  const headers = { "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" };
  addCors(headers);
  response.writeHead(status, headers);
  response.end(text);
}

/** 工程内相对路径 → 真实文件；越界、目录外与不存在都返回 null。 */
async function resolveProjectFile(key, relPath) {
  const dir = sceneDirFor(key);
  const candidate = dir ? resolveInside(dir, relPath) : null;
  if (!candidate) return null;
  try {
    const [root, actual] = await Promise.all([realpath(dir), realpath(candidate)]);
    const rel = relative(root, actual);
    if (!rel || isAbsolute(rel) || rel === ".." || rel.startsWith(".." + sep)) return null;
    const info = await stat(actual);
    return info.isFile() ? actual : null;
  } catch (error) {
    if (error.code !== "ENOENT" && error.code !== "ENOTDIR") throw error;
    return null;
  }
}

function cookTemplateLiteral(raw) {
  const simple = { n: "\n", t: "\t", r: "\r", b: "\b", f: "\f", v: "\v", 0: "\0" };
  return raw.replace(/\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|\r\n|[\s\S])/g, (_, escape) => {
    if (escape[0] === "u" && escape.length > 1) {
      const hex = escape[1] === "{" ? escape.slice(2, -1) : escape.slice(1);
      return String.fromCodePoint(parseInt(hex, 16));
    }
    if (escape[0] === "x" && escape.length === 3) return String.fromCharCode(parseInt(escape.slice(1), 16));
    if (escape === "\n" || escape === "\r\n" || escape === "\r") return "";
    return escape in simple ? simple[escape] : escape;
  });
}

/**
 * 从固定版本的内置引擎包里取出网页壁纸 shim 源码。
 * 上游把 shim 作为模板字符串内嵌在 webwallgl.mjs；这里按同一语义取字面量并校验入口标记，
 * 取不到就明确失败，不静默跳过 WE API。
 */
async function readWebShim() {
  if (webShimSource !== null) return webShimSource;
  const bundle = await readFile(resolve(PLUGIN_ROOT, "vendor/webwallgl/webwallgl.global.min.js"), "utf8");
  const literal = /const [A-Za-z0-9_$]+=\`((?:\\[\s\S]|[^\`\\])*)\`;/g;
  let match;
  while ((match = literal.exec(bundle))) {
    if (!match[1].startsWith('(function(r){"use strict";if(r.__weShimInstalled)')) continue;
    if (match[1].includes("${")) throw new Error("网页壁纸 shim 模板含插值，拒绝执行");
    const source = cookTemplateLiteral(match[1]);
    for (const marker of ["__weSeedProps", "__weApplyProps", "__wePushAudio", "__wePushPointer", "__weSiteRoot"]) {
      if (!source.includes(marker)) throw new Error(`网页壁纸 shim 缺少 ${marker}`);
    }
    webShimSource = source;
    return webShimSource;
  }
  throw new Error("内置 WebWallGL 包中未找到网页壁纸 shim");
}

async function readWebBridge() {
  if (webBridgeSource !== null) return webBridgeSource;
  webBridgeSource = await readFile(resolve(PLUGIN_ROOT, "web/web-bridge.js"), "utf8");
  return webBridgeSource;
}

function scriptTag(text, marker) {
  return `<script data-we-${marker}>${String(text).replace(/<\/script/gi, "<\\/script")}</script>`;
}

function injectWebHtml(html, tags) {
  const head = /<head[^>]*>/i.exec(html);
  if (head) {
    const at = head.index + head[0].length;
    return html.slice(0, at) + tags + html.slice(at);
  }
  const root = /<html[^>]*>/i.exec(html);
  if (root) {
    const at = root.index + root[0].length;
    return html.slice(0, at) + tags + html.slice(at);
  }
  return tags + html;
}

async function webSeedJson(key, entryRel) {
  const dir = sceneDirFor(key);
  const project = dir ? await readProject(dir) : null;
  if (!project) return "{}";
  const defs = parseUserPropDefs(project, userProps.get(key) || {}, { filePrefix: entryDirPrefix(entryRel) });
  const wire = {};
  for (const def of defs) {
    if (def.value !== null && def.value !== undefined) wire[def.name] = { value: def.value };
  }
  return JSON.stringify(wire);
}

/** 网页壁纸：HTML 注入 site-root → shim → focus guard → seed → 宿主桥；其余文件原样出。 */
async function serveWeb(request, response, token, key, relPath) {
  const method = (request.method || "GET").toUpperCase();
  if (method !== "GET" && method !== "HEAD") {
    denyMedia(response, 405, "web: 只支持 GET/HEAD");
    return;
  }
  const file = await resolveProjectFile(key, relPath);
  if (!file) {
    denyMedia(response, 404, "web: 文件不存在");
    return;
  }
  if (mimeFor(file).startsWith("text/html")) {
    const [html, shim, bridge, seed] = await Promise.all([
      readFile(file, "utf8"),
      readWebShim(),
      readWebBridge(),
      webSeedJson(key, relPath),
    ]);
    const siteRoot = `/web/${token}/${key}/`;
    const tags = [
      scriptTag(`window.__weSiteRoot=${JSON.stringify(siteRoot)};`, "site-root"),
      scriptTag(shim, "shim"),
      scriptTag(focusGuardSource(), "focus-guard"),
      scriptTag(`window.__weSeedProps(${seed});`, "seed"),
      scriptTag(bridge, "bridge"),
    ].join("");
    const body = injectWebHtml(html, tags);
    const headers = { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "Referrer-Policy": "no-referrer" };
    addCors(headers);
    headers["Content-Length"] = String(Buffer.byteLength(body));
    response.writeHead(200, headers);
    if (method === "HEAD") {
      response.end();
      return;
    }
    response.end(body);
    return;
  }
  await serveLocalFile(request, response, file, { noStore: true });
}

function importsRoot() {
  return dataDir ? join(dataDir, "imports") : "";
}

function uploadsTempRoot() {
  return dataDir ? join(dataDir, "upload-tmp") : "";
}

/** 依据文件头判断真实媒体类型，避免只信客户端声明的 MIME。 */
function sniffImportMime(head) {
  if (head.length >= 8 && head.subarray(0, 4).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47]))) {
    return "image/png";
  }
  if (head.length >= 3 && head[0] === 0xff && head[1] === 0xd8 && head[2] === 0xff) return "image/jpeg";
  if (head.length >= 12 && head.subarray(0, 4).toString("latin1") === "RIFF" && head.subarray(8, 12).toString("latin1") === "WEBP") {
    return "image/webp";
  }
  if (head.length >= 6 && head.subarray(0, 4).toString("latin1") === "GIF8") return "image/gif";
  if (head.length >= 12 && head.subarray(4, 8).toString("latin1") === "ftyp") return "video/mp4";
  if (head.length >= 4 && head.subarray(0, 4).equals(Buffer.from([0x1a, 0x45, 0xdf, 0xa3]))) return "video/webm";
  return "";
}

function importKindOf(mime) {
  if (IMPORT_IMAGE.has(mime)) return "image";
  if (IMPORT_VIDEO.has(mime)) return "video";
  return "";
}

async function readHead(file, length = 16) {
  const stream = createReadStream(file, { start: 0, end: length - 1 });
  const chunks = [];
  let total = 0;
  for await (const chunk of stream) {
    chunks.push(chunk);
    total += chunk.length;
    if (total >= length) break;
  }
  return Buffer.concat(chunks).subarray(0, length);
}

function cleanImportName(raw) {
  const name = basename(String(raw || "").replace(/\\/g, "/")).replace(/[\u0000-\u001f\u007f]/g, "").trim().slice(0, 100);
  return name || "自定义壁纸";
}

async function cleanupUpload(uploadId) {
  uploads.delete(uploadId);
  await unlink(join(uploadsTempRoot(), `${uploadId}.part`)).catch(() => {});
}

/**
 * 分段上传：设置页在用户手势后按块 POST 到插件数据目录的临时文件，
 * 只有 final=1 时校验文件头与大小后落入 imports/<id>/，取消或中断会清理。
 */
async function serveUpload(request, response, uploadId, url) {
  if (!IMPORT_ID_RE.test(uploadId)) {
    denyMedia(response, 400, "upload: 上传标识不合法");
    return;
  }
  if (request.method === "DELETE" || url.searchParams.get("abort") === "1") {
    await cleanupUpload(uploadId);
    const headers = { "Content-Type": "application/json", "Cache-Control": "no-store" };
    addCors(headers);
    response.writeHead(200, headers);
    response.end(JSON.stringify({ ok: true, aborted: true }));
    return;
  }
  if (request.method !== "POST") {
    denyMedia(response, 405, "upload: 只支持 POST/DELETE");
    return;
  }
  if (url.searchParams.get("final") === "1") {
    const session = uploads.get(uploadId);
    if (!session) {
      denyMedia(response, 409, "upload: 上传会话不存在或已中断");
      return;
    }
    const part = join(uploadsTempRoot(), `${uploadId}.part`);
    let info;
    try {
      info = await stat(part);
    } catch {
      denyMedia(response, 409, "upload: 临时文件不存在");
      return;
    }
    if (!info.isFile() || info.size <= 0 || info.size !== session.size) {
      denyMedia(response, 409, "upload: 分块不完整");
      return;
    }
    // 客户端声明总大小后必须收满；提前调用 final 不能把半截文件当成完整导入。
    if (info.size !== session.total) {
      denyMedia(response, 409, `upload: 尚未收完（已收 ${info.size}/${session.total}）`);
      return;
    }
    const limit = session.kind === "video" ? MAX_IMPORT_VIDEO : MAX_IMPORT_IMAGE;
    if (info.size > limit) {
      await cleanupUpload(uploadId);
      denyMedia(response, 413, "upload: 超出大小上限");
      return;
    }
    const head = await readHead(part).catch(() => Buffer.alloc(0));
    const mime = sniffImportMime(head);
    if (!mime || importKindOf(mime) !== session.kind || !((session.kind === "video" ? IMPORT_VIDEO : IMPORT_IMAGE).has(mime))) {
      await cleanupUpload(uploadId);
      denyMedia(response, 415, "upload: 文件格式不受支持");
      return;
    }
    const name = cleanImportName(url.searchParams.get("name"));
    const ext = (session.kind === "video" ? IMPORT_VIDEO : IMPORT_IMAGE).get(mime);
    const dir = join(importsRoot(), uploadId);
    await mkdir(dir, { recursive: true });
    const file = `media${ext}`;
    await rename(part, join(dir, file));
    const key = createHash("sha1").update(resolve(dir).toLowerCase()).digest("hex").slice(0, 16);
    const title = name.replace(/\.(png|jpe?g|webp|gif|mp4|webm)$/i, "") || "自定义壁纸";
    await writeFile(
      join(dir, "project.json"),
      `${JSON.stringify({ title, type: session.kind, file, preview: file, general: { properties: {} } }, null, 2)}\n`,
      "utf8",
    );
    await writeFile(
      join(dir, ".hino-import.json"),
      `${JSON.stringify({ name, bytes: info.size, mime, importedAt: new Date().toISOString() }, null, 2)}\n`,
      "utf8",
    );
    uploads.delete(uploadId);
    cachedList = null;
    if (media) media.dirs.set(key, resolve(dir));
    const headers = { "Content-Type": "application/json", "Cache-Control": "no-store" };
    addCors(headers);
    response.writeHead(200, headers);
    response.end(JSON.stringify({ ok: true, key, name, bytes: info.size, type: session.kind }));
    return;
  }
  const kind = String(url.searchParams.get("kind") || "");
  if (kind !== "image" && kind !== "video") {
    denyMedia(response, 400, "upload: kind 必须是 image 或 video");
    return;
  }
  const offset = Number(url.searchParams.get("offset") || 0);
  const total = Number(url.searchParams.get("size") || 0);
  const limit = kind === "video" ? MAX_IMPORT_VIDEO : MAX_IMPORT_IMAGE;
  if (!Number.isInteger(offset) || offset < 0 || !Number.isInteger(total) || total <= 0 || total > limit) {
    denyMedia(response, 400, "upload: 分块参数或大小不合法");
    return;
  }
  const part = join(uploadsTempRoot(), `${uploadId}.part`);
  await mkdir(uploadsTempRoot(), { recursive: true });
  let session = uploads.get(uploadId);
  if (offset === 0) {
    await unlink(part).catch(() => {});
    session = { size: 0, total, kind };
    uploads.set(uploadId, session);
  } else if (!session) {
    denyMedia(response, 409, "upload: 上传会话不存在或已中断");
    return;
  }
  if (offset !== session.size) {
    denyMedia(response, 409, `upload: 分块偏移不一致（期望 ${session.size}）`);
    return;
  }
  await pipeline(request, createWriteStream(part, { flags: offset === 0 ? "w" : "a" }));
  session.size = (await stat(part)).size;
  if (session.size > limit || session.size > total) {
    await cleanupUpload(uploadId);
    denyMedia(response, 413, "upload: 超出声明大小");
    return;
  }
  const headers = { "Content-Type": "application/json", "Cache-Control": "no-store" };
  addCors(headers);
  response.writeHead(200, headers);
  response.end(JSON.stringify({ ok: true, received: session.size, total }));
}

/** 只允许删除插件自己导入的副本。 */
async function removeImported(key) {
  const dir = sceneDirFor(key);
  if (!dir || !importsRoot()) throw new Error("壁纸工程不存在");
  const root = resolve(importsRoot());
  const target = resolve(dir);
  const rel = relative(root, target);
  if (!rel || isAbsolute(rel) || rel === ".." || rel.startsWith(`..${sep}`) || rel.split(sep).length !== 1) {
    throw new Error("只能删除插件导入的壁纸");
  }
  await rm(target, { recursive: true, force: true });
  if (media) media.dirs.delete(key);
  cachedList = null;
  return { ok: true, key };
}

async function serveMedia(request, response) {
  if (request.method === "OPTIONS") {
    const headers = {};
    addCors(headers);
    response.writeHead(204, headers);
    response.end();
    return;
  }
  const url = new URL(request.url, "http://127.0.0.1");
  const pieces = url.pathname.split("/").filter(Boolean);
  const token = pieces[1] || "";
  const cap = capabilities.get(token) || null;
  if (!cap) {
    denyMedia(response, 403, "media: 能力令牌无效或已失效");
    return;
  }
  if (pieces[0] === "live" && capabilityAllows(cap, ["scene"])) {
    await serveLive(request, response, pieces.slice(2).map((piece) => decodeURIComponent(piece)).join("/"));
    return;
  }
  if (pieces[0] === "progress" && pieces[2] && capabilityAllows(cap, ["scene"], pieces[2])) {
    serveProgress(response, pieces[2]);
    return;
  }
  if (pieces[0] === "scene-video" && pieces[2] && capabilityAllows(cap, ["scene"], pieces[2])) {
    await serveSceneVideo(request, response, pieces[2]);
    return;
  }
  if (pieces[0] === "scene-sources" && pieces[2] && capabilityAllows(cap, ["scene"], pieces[2])) {
    await serveSceneSources(response, pieces[2], token);
    return;
  }
  if (pieces[0] === "scene-frame" && pieces[2] && capabilityAllows(cap, ["scene"], pieces[2])) {
    await serveFrameAsset(request, response, pieces[2], "frame");
    return;
  }
  if (pieces[0] === "custom-frame" && pieces[2]) {
    if (request.method === "POST") {
      if (!capabilityAllows(cap, ["import"], pieces[2])) {
        denyMedia(response, 403, "custom-frame: 该能力不能写入自定义画面");
        return;
      }
    } else if (!capabilityAllows(cap, ["scene", "surface"], pieces[2])) {
      denyMedia(response, 403, "custom-frame: 该能力不能读取自定义画面");
      return;
    }
    await serveFrameAsset(request, response, pieces[2], "custom");
    return;
  }
  if (pieces[0] === "upload" && pieces[2] && capabilityAllows(cap, ["import"], "")) {
    await serveUpload(request, response, pieces[2], url);
    return;
  }
  if (pieces[0] === "web" && pieces.length >= 3 && pieces[2] && capabilityAllows(cap, ["web"], pieces[2])) {
    const relPath = pieces.slice(3).map((piece) => decodeURIComponent(piece)).join("/");
    if (!relPath) {
      denyMedia(response, 404, "web: 缺少入口路径");
      return;
    }
    await serveWeb(request, response, token, pieces[2], relPath);
    return;
  }
  if (pieces[0] === "spectrum" && pieces.length === 2 && capabilityAllows(cap, ["media"], "")) {
    if (!dataDir) {
      sendMediaJson(response, { ok: false, reason: "media_data_dir_missing", bands: new Array(64).fill(0), level: 0, silent: true });
      return;
    }
    sendMediaJson(response, await ensureMediaBridge().spectrum());
    return;
  }
  if (pieces[0] === "now-playing" && pieces.length === 2 && capabilityAllows(cap, ["media"], "")) {
    if (!dataDir) {
      sendMediaJson(response, { ok: false, reason: "media_data_dir_missing", hasMedia: false });
      return;
    }
    const value = await ensureMediaBridge().nowPlaying();
    if (value && value.hasMedia && value.hasThumbnail) {
      // 网页壁纸只拿到封面令牌：同一 URL 不能读取频谱或正在播放。
      value.thumbnail = `${media.origin}/artwork/${coverToken}?v=${encodeURIComponent(value.thumbnailVersion || "")}`;
    }
    sendMediaJson(response, value);
    return;
  }
  if (pieces[0] === "artwork" && pieces.length === 2 && capabilityAllows(cap, ["media", "cover"], "")) {
    if (!dataDir) {
      denyMedia(response, 404, "media: 没有封面");
      return;
    }
    const file = ensureMediaBridge().artworkFile();
    if (!file) {
      denyMedia(response, 404, "media: 没有封面");
      return;
    }
    try {
      const info = await stat(file.path);
      if (!info.isFile() || info.size > 16 * 1024 * 1024) {
        denyMedia(response, 404, "media: 封面不可用");
        return;
      }
      const bytes = await readFile(file.path);
      const headers = { "Content-Type": file.mime, "Cache-Control": "no-store" };
      addCors(headers);
      response.writeHead(200, headers);
      response.end(bytes);
    } catch {
      denyMedia(response, 404, "media: 封面读取失败");
    }
    return;
  }
  if (pieces[0] !== "p" || pieces.length < 4 || !capabilityAllows(cap, ["surface", "scene", "web"], pieces[2])) {
    denyMedia(response, 403, "media: 路径或能力不匹配");
    return;
  }
  const key = pieces[2];
  const relPath = pieces.slice(3).map((piece) => decodeURIComponent(piece)).join("/");
  const file = await resolveProjectFile(key, relPath);
  if (!file) {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("media: 文件不存在");
    return;
  }
  const info = await stat(file);
  const total = info.size;
  const range = parseRange(request.headers.range, total);
  const transfer = request.method === "GET" ? trackTransfer(key, relPath, total, range) : null;
  const etag = `W/"${total.toString(16)}-${Math.round(info.mtimeMs).toString(16)}"`;
  const headers = {
    "Referrer-Policy": "no-referrer",
    "Content-Type": mimeFor(file),
    "Accept-Ranges": "bytes",
    ETag: etag,
    "Last-Modified": info.mtime.toUTCString(),
  };
  addCors(headers);
  if (range === null && request.headers["if-none-match"] === etag) {
    response.writeHead(304, headers);
    response.end();
    return;
  }
  if (range === null) {
    response.writeHead(200, { ...headers, "Content-Length": String(total) });
    await pipeFile(file, response, transfer);
    return;
  }
  if (range.unsatisfiable) {
    response.writeHead(416, { ...headers, "Content-Range": `bytes */${total}` });
    response.end();
    return;
  }
  const { start, end } = range;
  response.writeHead(206, {
    ...headers,
    "Content-Length": String(end - start + 1),
    "Content-Range": `bytes ${start}-${end}/${total}`,
  });
  await pipeFile(file, response, transfer, { start, end });
}

/** 记录一次 `/p` 传输：字节进度与中止状态供渲染页判断“传输停滞”、供验收确认旧请求已取消。 */
function trackTransfer(key, relPath, total, range) {
  const now = Date.now();
  const entry = {
    id: transfers.length ? transfers[transfers.length - 1].id + 1 : 1,
    key,
    path: relPath,
    total,
    start: range && !range.unsatisfiable ? range.start : 0,
    end: range && !range.unsatisfiable ? range.end : total - 1,
    bytes: 0,
    startedAt: now,
    lastAt: now,
    done: false,
    aborted: false,
  };
  transfers.push(entry);
  if (transfers.length > TRANSFER_LOG_MAX) transfers.shift();
  latestTransfer.set(key, entry);
  return entry;
}

async function pipeFile(file, response, transfer, options) {
  const stream = createReadStream(file, options);
  if (transfer) {
    stream.on("data", (chunk) => {
      transfer.bytes += chunk.length;
      transfer.lastAt = Date.now();
    });
  }
  response.once("close", () => {
    if (!transfer) return;
    transfer.done = response.writableFinished;
    transfer.aborted = !response.writableFinished;
  });
  await pipeline(stream, response);
}

/** 背景页轮询的媒体状态：短小 JSON，禁止缓存。 */
function sendMediaJson(response, value) {
  const headers = { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store" };
  addCors(headers);
  response.writeHead(200, headers);
  response.end(JSON.stringify(value));
}

/** 渲染页轮询的传输进度（只读内存，不触发磁盘读取）。 */
function serveProgress(response, key) {
  const entry = latestTransfer.get(key) || null;
  const headers = { "Content-Type": "application/json; charset=utf-8" };
  addCors(headers);
  headers["Cache-Control"] = "no-store";
  response.writeHead(200, headers);
  response.end(
    JSON.stringify({
      key,
      now: Date.now(),
      transfer: entry
        ? {
            path: entry.path,
            total: entry.total,
            bytes: entry.bytes,
            startedAt: entry.startedAt,
            lastAt: entry.lastAt,
            done: entry.done,
            aborted: entry.aborted,
          }
        : null,
    }),
  );
}

/** 通用本地文件响应：Range/ETag/no-store；用于作者内嵌视频、抓帧与自定义画面。 */
async function serveLocalFile(request, response, file, options = {}) {
  const method = (request.method || "GET").toUpperCase();
  if (method !== "GET" && method !== "HEAD") {
    response.writeHead(405, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("只支持 GET/HEAD");
    return;
  }
  let info;
  try {
    info = await stat(file);
    if (!info.isFile()) throw new Error("not a file");
  } catch {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("文件不存在");
    return;
  }
  const total = info.size;
  const range = parseRange(request.headers.range, total);
  const etag = `W/"${total.toString(16)}-${Math.round(info.mtimeMs).toString(16)}"`;
  const headers = {
    "Referrer-Policy": "no-referrer",
    "Content-Type": options.contentType || mimeFor(file),
    "Accept-Ranges": "bytes",
    ETag: etag,
    "Last-Modified": info.mtime.toUTCString(),
  };
  addCors(headers);
  if (options.noStore) headers["Cache-Control"] = "no-store";
  if (range === null && request.headers["if-none-match"] === etag) {
    response.writeHead(304, headers);
    response.end();
    return;
  }
  if (range && range.unsatisfiable) {
    response.writeHead(416, { ...headers, "Content-Range": `bytes */${total}` });
    response.end();
    return;
  }
  if (!range) {
    response.writeHead(200, { ...headers, "Content-Length": String(total) });
    if (method === "HEAD") {
      response.end();
      return;
    }
    await pipeline(createReadStream(file), response);
    return;
  }
  response.writeHead(206, {
    ...headers,
    "Content-Length": String(range.end - range.start + 1),
    "Content-Range": `bytes ${range.start}-${range.end}/${total}`,
  });
  if (method === "HEAD") {
    response.end();
    return;
  }
  await pipeline(createReadStream(file, { start: range.start, end: range.end }), response);
}

function sceneDirFor(key) {
  return media ? media.dirs.get(key) || null : null;
}

async function dataPath(...parts) {
  if (!dataDir) throw new Error("插件数据目录不可用");
  const dir = join(dataDir, ...parts.slice(0, -1));
  await mkdir(dir, { recursive: true });
  return join(dir, parts[parts.length - 1]);
}

/**
 * Scene 的磁盘容器：project.json 里的 file 常是包内的 scene.json（打包工程磁盘上并不存在），
 * 这时回落到同目录的 scene.pkg；拆包工程的 scene.json 是真实文件或目录。
 */
async function sceneContainer(dir, project) {
  for (const candidate of [resolve(dir, project.file), resolve(dir, "scene.pkg")]) {
    try {
      const info = await stat(candidate);
      return { path: candidate, info };
    } catch {
      /* 试下一个候选 */
    }
  }
  return null;
}

async function sceneVideoFile(key) {
  const dir = sceneDirFor(key);
  if (!dir) return null;
  const project = await readProject(dir);
  if (!project || project.type !== "scene") return null;
  const container = await sceneContainer(dir, project);
  if (!container) return null;
  const mainAbs = container.path;
  const info = container.info;
  const target = await dataPath("scene-video", `${key}-${Math.round(info.mtimeMs)}.mp4`);
  if (await pathExists(target)) return target;
  let bytes = null;
  if (extname(mainAbs).toLowerCase() === ".pkg") {
    bytes = await probeThenExtract(mainAbs);
  } else if (await isDirectory(mainAbs)) {
    bytes = extractSceneVideoFromDir(mainAbs);
  }
  if (!bytes || !bytes.length) return null;
  const temp = `${target}.tmp`;
  await writeFile(temp, bytes);
  await rename(temp, target);
  return target;
}

async function probeThenExtract(mainAbs) {
  try {
    if (!(await probeSceneVideoFromPkgFile(mainAbs))) return null;
  } catch {
    return null;
  }
  return extractSceneVideoFromPkgFile(mainAbs);
}

async function hasSceneVideo(key, dir, project, mainAbs, mtimeMs) {
  const stamp = `${key}:${Math.round(mtimeMs)}:${project.file}`;
  if (videoPresence.has(stamp)) return videoPresence.get(stamp);
  let present = false;
  try {
    if (extname(mainAbs).toLowerCase() === ".pkg") {
      present = Boolean(await probeSceneVideoFromPkgFile(mainAbs));
    } else if (await isDirectory(mainAbs)) {
      present = Boolean(extractSceneVideoFromDir(mainAbs));
    }
  } catch {
    present = false;
  }
  videoPresence.set(stamp, present);
  return present;
}

async function serveSceneVideo(request, response, key) {
  const file = await sceneVideoFile(key);
  if (!file) {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("该 Scene 没有作者内嵌视频");
    return;
  }
  await serveLocalFile(request, response, file, { contentType: "video/mp4" });
}

async function customFrameFile(key) {
  if (!dataDir) return null;
  let names = [];
  try {
    names = await readdir(join(dataDir, "custom"));
  } catch {
    return null;
  }
  const match = names.find((name) => name.startsWith(`${key}.`));
  return match ? join(dataDir, "custom", match) : null;
}

async function serveFrameAsset(request, response, key, kind) {
  if (!/^[0-9a-f]{1,32}$/i.test(key)) {
    response.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
    response.end("无效的工程标识");
    return;
  }
  const method = (request.method || "GET").toUpperCase();
  if (method === "POST") {
    const type = String(request.headers["content-type"] || "").split(";")[0].trim().toLowerCase();
    const ext = CUSTOM_IMAGE.get(type);
    if (!ext) {
      response.writeHead(415, { "Content-Type": "text/plain; charset=utf-8" });
      response.end("只接受 PNG / JPEG / WebP");
      return;
    }
    let body;
    try {
      body = await readBody(request, MAX_FRAME_BYTES);
    } catch (error) {
      response.writeHead(413, { "Content-Type": "text/plain; charset=utf-8" });
      response.end(String(error.message || error));
      return;
    }
    const valid =
      (ext === ".png" && body.subarray(0, 8).toString("hex") === "89504e470d0a1a0a") ||
      (ext === ".jpg" && body.subarray(0, 3).toString("hex") === "ffd8ff") ||
      (ext === ".webp" && body.subarray(0, 4).toString("ascii") === "RIFF" && body.subarray(8, 12).toString("ascii") === "WEBP");
    if (!valid) {
      response.writeHead(400, { "Content-Type": "text/plain; charset=utf-8" });
      response.end("文件内容与类型不匹配");
      return;
    }
    const target = await dataPath(kind === "frame" ? "frames" : "custom", `${key}${ext}`);
    const temp = `${target}.tmp`;
    await writeFile(temp, body);
    await rename(temp, target);
    if (kind === "custom") {
      for (const [otherType, otherExt] of CUSTOM_IMAGE) {
        if (otherType === type) continue;
        await unlink(join(dataDir, "custom", `${key}${otherExt}`)).catch(() => {});
      }
    }
    const headers = {};
    addCors(headers);
    headers["Content-Type"] = "application/json; charset=utf-8";
    response.writeHead(200, headers);
    response.end(JSON.stringify({ ok: true, bytes: body.length, type }));
    return;
  }
  const file = kind === "frame" ? await dataPath("frames", `${key}.png`) : await customFrameFile(key);
  if (!file || !(await pathExists(file))) {
    response.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    response.end(kind === "frame" ? "尚无抓帧" : "尚未导入自定义画面");
    return;
  }
  await serveLocalFile(request, response, file, { noStore: true });
}

function readBody(request, limit) {
  return new Promise((resolvePromise, reject) => {
    const chunks = [];
    let size = 0;
    request.on("data", (chunk) => {
      size += chunk.length;
      if (size > limit) {
        reject(new Error(`请求体超过 ${limit} 字节`));
        request.destroy();
        return;
      }
      chunks.push(chunk);
    });
    request.on("end", () => resolvePromise(Buffer.concat(chunks)));
    request.on("error", reject);
  });
}

function parseRange(value, total) {
  if (!value || total === 0) return null;
  const match = /^bytes=(\d*)-(\d*)$/.exec(String(value).trim());
  if (!match) return null;
  const [, rawStart, rawEnd] = match;
  if (!rawStart && !rawEnd) return null;
  if (!rawStart) {
    const suffix = Number(rawEnd);
    if (!Number.isFinite(suffix) || suffix <= 0) return { unsatisfiable: true };
    return { start: Math.max(0, total - suffix), end: total - 1 };
  }
  const start = Number(rawStart);
  if (!Number.isFinite(start) || start >= total) return { unsatisfiable: true };
  const end = rawEnd ? Math.min(Number(rawEnd), total - 1) : total - 1;
  if (!Number.isFinite(end) || end < start) return { unsatisfiable: true };
  return { start, end };
}

function resolveInside(dir, relPath) {
  if (!relPath || relPath.includes("\0") || relPath.includes("\\") || relPath.includes(":") || isAbsolute(relPath)) {
    return null;
  }
  const root = resolve(dir);
  const target = resolve(root, relPath);
  if (target !== root && !target.startsWith(root + sep)) return null;
  return target;
}

async function pathExists(target) {
  try {
    await stat(target);
    return true;
  } catch {
    return false;
  }
}

async function isDirectory(target) {
  try {
    return (await stat(target)).isDirectory();
  } catch {
    return false;
  }
}

function steamPathFromRegistry() {
  return new Promise((resolvePromise) => {
    const reg = join(process.env.SystemRoot || "C:\\Windows", "System32", "reg.exe");
    execFile(
      reg,
      ["query", "HKCU\\Software\\Valve\\Steam", "/v", "SteamPath"],
      { encoding: "utf8", windowsHide: true, timeout: 5000 },
      (error, stdout) => {
        if (error) {
          resolvePromise(null);
          return;
        }
        const match = /SteamPath\s+REG_SZ\s+(.+)/i.exec(stdout || "");
        resolvePromise(match ? normalize(match[1].trim()) : null);
      },
    );
  });
}

async function steamProbeDirs() {
  const registry = await steamPathFromRegistry();
  return [...(registry ? [registry] : []), ...STEAM_PROBE_DIRS];
}

async function librariesFromVdf(vdfPath) {
  let text;
  try {
    text = await readFile(vdfPath, "utf8");
  } catch {
    return [];
  }
  const libraries = [];
  let current = null;
  for (const line of text.split(/\r?\n/)) {
    const match = /^\s*"path"\s+"([^"]+)"\s*$/.exec(line);
    if (match) {
      current = match[1].replace(/\\\\/g, "\\");
      continue;
    }
    if (current && line.includes(WE_APPID) && !libraries.includes(current)) {
      libraries.push(current);
    }
  }
  return libraries;
}

function uniquePaths(paths) {
  const seen = new Set();
  const out = [];
  for (const item of paths) {
    const key = normalize(item).toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(normalize(item));
  }
  return out;
}

async function locateWallpaperEngine() {
  const probes = await steamProbeDirs();
  const libraries = [];
  for (const probe of probes) {
    const vdf = join(probe, "steamapps", "libraryfolders.vdf");
    if (await pathExists(vdf)) libraries.push(...(await librariesFromVdf(vdf)));
  }
  const roots = uniquePaths([...probes, ...libraries]);
  const candidates = roots.map((root) => join(root, "steamapps", "common", "wallpaper_engine"));
  candidates.push("C:\\Program Files (x86)\\Wallpaper Engine");
  for (const candidate of candidates) {
    const dir = normalize(candidate);
    for (const marker of WE_INSTALL_MARKERS) {
      if (await pathExists(join(dir, marker))) return dir;
    }
  }
  return null;
}

async function owningLibraries() {
  const libraries = [];
  for (const probe of await steamProbeDirs()) {
    const vdf = join(probe, "steamapps", "libraryfolders.vdf");
    if (await pathExists(vdf)) {
      for (const library of await librariesFromVdf(vdf)) libraries.push(library);
    }
    if (await pathExists(join(probe, "steamapps", "workshop", "content", WE_APPID))) {
      libraries.push(probe);
    }
  }
  return uniquePaths(libraries);
}

async function listImages(dir) {
  const out = [];
  async function walk(current, prefix, depth) {
    let entries;
    try {
      entries = await readdir(current, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (out.length >= SLIDE_MAX) return;
      if (entry.name.startsWith(".")) continue;
      const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
      if (entry.isDirectory()) {
        if (depth < SLIDE_MAX_DEPTH) await walk(join(current, entry.name), rel, depth + 1);
      } else if (IMAGE_EXT_RE.test(entry.name)) {
        out.push(rel);
      }
    }
  }
  await walk(dir, "", 0);
  out.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
  return out;
}

function schemeColor(project) {
  const value = project?.general?.properties?.schemecolor?.value;
  if (typeof value !== "string") return null;
  const parts = value.split(/\s+/).map((item) => Number(item));
  if (parts.length < 3 || parts.some((item) => !Number.isFinite(item))) return null;
  const [r, g, b] = parts.map((item) => Math.max(0, Math.min(255, Math.round(item))));
  return `rgb(${r}, ${g}, ${b})`;
}

async function readPictureProject(dir, project) {
  const preset = project && typeof project.preset === "object" ? project.preset : null;
  if (!preset) return null;
  const mode = Number(preset.wallpapermode);
  const custom = typeof preset.customdirectory === "string" ? preset.customdirectory.trim() : "";
  const single = typeof preset.image === "string" ? preset.image.trim() : "";
  const slides = [];
  if (custom && (mode === 1 || mode === 2)) {
    const prefix = custom.replace(/\\/g, "/").replace(/\/+$/, "");
    for (const name of await listImages(resolve(dir, custom))) {
      slides.push(prefix ? `${prefix}/${name}` : name);
    }
  } else if (single && IMAGE_EXT_RE.test(single) && (await pathExists(resolve(dir, single)))) {
    slides.push(single);
  }
  if (!slides.length) return null;
  const switchTimes = Number(preset.imageswitchtimes);
  return {
    file: slides[0],
    slides,
    slideIntervalMs: SLIDE_SWITCH_MS[switchTimes] || null,
  };
}

function inferType(file) {
  if (/\.(mp4|webm|mkv|avi|mov)$/i.test(file)) return "video";
  if (/\.(html?|js)$/i.test(file)) return "web";
  if (IMAGE_EXT_RE.test(file)) return "image";
  return "scene";
}

async function readProject(dir) {
  const manifestPath = join(dir, "project.json");
  let text;
  try {
    text = await readFile(manifestPath, "utf8");
  } catch {
    return null;
  }
  let project;
  try {
    project = JSON.parse(text);
  } catch {
    return null;
  }
  if (!project || typeof project !== "object") return null;
  const declared = typeof project.type === "string" ? project.type.toLowerCase() : "";
  let file = typeof project.file === "string" && project.file !== "" ? project.file : null;
  let type;
  let slides = [];
  let slideIntervalMs = null;
  if (file) {
    type = declared ? (KINDS.includes(declared) ? declared : "scene") : inferType(file);
    if (type === "image") slides = [file];
  } else {
    const picture = await readPictureProject(dir, project);
    if (!picture) return null;
    file = picture.file;
    slides = picture.slides;
    slideIntervalMs = picture.slideIntervalMs;
    type = "image";
  }
  return {
    id: basename(dir),
    title: typeof project.title === "string" ? project.title : basename(dir),
    type,
    file,
    general: project.general && typeof project.general === "object" ? project.general : null,
    preview: (typeof project.preview === "string" ? project.preview : null) || (type === "image" ? file : null),
    slides,
    slideIntervalMs,
    schemeColor: schemeColor(project),
  };
}

function containedIn(dir, relPath) {
  const escaped = resolveInside(dir, relPath);
  return escaped !== null && escaped !== resolve(dir);
}

async function enabledExtraRoots() {
  const raw = typeof config.extraRoots === "string" ? config.extraRoots : "";
  return raw
    .split(/[;\r\n]/)
    .map((entry) => entry.trim())
    .filter(Boolean);
}

async function scanRoots() {
  const roots = [];
  if (dataDir) {
    const imports = join(dataDir, "imports");
    await mkdir(imports, { recursive: true });
    roots.push({ path: imports, kind: "imported" });
  }
  const installDir = await locateWallpaperEngine();
  if (installDir) {
    for (const sub of ["defaultprojects", "myprojects"]) {
      const candidate = join(installDir, "projects", sub);
      if (await pathExists(candidate)) {
        roots.push({ path: candidate, kind: `we-${sub}` });
      }
    }
  }
  for (const library of await owningLibraries()) {
    const workshop = join(library, "steamapps", "workshop", "content", WE_APPID);
    if (await pathExists(workshop)) roots.push({ path: workshop, kind: "steam-workshop" });
  }
  for (const extra of await enabledExtraRoots()) {
    const resolved = resolve(extra);
    if (!(await pathExists(resolved))) {
      roots.push({ path: resolved, kind: "custom", missing: true });
    } else if (await pathExists(join(resolved, "project.json"))) {
      roots.push({ path: resolved, kind: "custom-project" });
    } else {
      roots.push({ path: resolved, kind: "custom" });
    }
  }
  return roots;
}

async function scanSignature(roots) {
  const hash = createHash("sha1");
  hash.update("hino-we-scan-v1\0");
  for (const root of roots) {
    let stamp = "missing";
    try {
      const info = await stat(root.path);
      stamp = `${Math.round(info.mtimeMs)}:${info.size}`;
    } catch {
      stamp = "missing";
    }
    hash.update(`${root.kind}\0${root.path}\0${stamp}\0`);
  }
  return hash.digest("hex");
}

async function enumerateWallpapers() {
  const roots = await scanRoots();
  const signature = await scanSignature(roots);
  if (cachedList && cachedList.signature === signature) return cachedList.value;

  const items = [];
  const seenDirs = new Set();
  const reported = [];
  const errors = [];
  const dirs = new Map();

  async function addProject(dir, rootKind) {
    const key = createHash("sha1").update(resolve(dir).toLowerCase()).digest("hex").slice(0, 16);
    if (seenDirs.has(key)) return;
    const project = await readProject(dir);
    if (!project) return;
    seenDirs.add(key);
    const fileSafe = typeof project.file === "string" && containedIn(dir, project.file);
    if (!fileSafe) {
      errors.push(`${rootKind}: ${basename(dir)} 的主文件越界，已忽略。`);
      return;
    }
    const previewSafe = typeof project.preview === "string" && containedIn(dir, project.preview);
    const slides = Array.isArray(project.slides)
      ? project.slides.filter((name) => typeof name === "string" && containedIn(dir, name))
      : [];
    const supported = project.type === "image" || project.type === "video" || project.type === "web" || project.type === "scene";
    let imported = null;
    if (rootKind === "imported") {
      try {
        imported = JSON.parse(await readFile(join(dir, ".hino-import.json"), "utf8"));
      } catch {
        imported = { name: `${project.title}.${project.file.split(".").pop()}` };
      }
    }
    items.push({
      key,
      id: project.id,
      title: project.title,
      type: project.type,
      file: project.file,
      preview: previewSafe ? project.preview : null,
      slides: project.type === "image" ? slides : [],
      slideIntervalMs: project.slideIntervalMs,
      schemeColor: project.schemeColor,
      source: rootKind,
      imported,
      supported,
      unsupportedReason: supported ? null : unsupportedReason(project.type),
    });
    dirs.set(key, resolve(dir));
  }

  for (const root of roots) {
    if (root.missing) {
      errors.push(`自定义目录不存在：${root.path}`);
      continue;
    }
    let count = 0;
    if (root.kind === "custom-project") {
      await addProject(root.path, root.kind);
      count += 1;
    } else {
      let entries;
      try {
        entries = await readdir(root.path, { withFileTypes: true });
      } catch (error) {
        errors.push(`${root.kind}: 无法读取 ${root.path}（${error.code || error.message}）`);
        continue;
      }
      for (const entry of entries) {
        if (!entry.isDirectory()) continue;
        await addProject(join(root.path, entry.name), root.kind);
        count += 1;
      }
    }
    reported.push({ path: root.path, kind: root.kind, entries: count });
  }

  items.sort((a, b) => a.title.localeCompare(b.title, "zh-CN", { numeric: true }));

  if (media) {
    media.dirs = dirs;
  } else {
    pendingDirs = dirs;
  }
  const value = { items, roots: reported, errors, signature, scannedAt: Date.now() };
  cachedList = { signature, value };
  return value;
}

function unsupportedReason(type) {
  if (type === "application") {
    return "Application 壁纸需要运行外部程序，Hino 首版不支持。";
  }
  return `壁纸类型 ${type} 暂不支持。`;
}

/**
 * Scene 回退链来源：作者内嵌视频 → 上次真实抓帧 → 自定义画面，外加作者预览与主题色。
 * 渲染页在装配失败时会重新拉取这里的结果，避免使用创建 iframe 时尚不存在的抓帧。
 */
async function sceneSourcesFor(key, token) {
  const result = { key, type: "scene", video: null, frame: null, custom: null, preview: null, schemeColor: null };
  if (!media || !key || !token) return result;
  const dir = sceneDirFor(key);
  if (!dir) return result;
  const project = await readProject(dir);
  if (!project || project.type !== "scene") return result;
  result.schemeColor = project.schemeColor;
  const container = await sceneContainer(dir, project);
  if (!container) return result;
  const mainAbs = container.path;
  const info = container.info;
  const base = media.origin;
  const t = token;
  if (await hasSceneVideo(key, dir, project, mainAbs, info.mtimeMs)) {
    result.video = `${base}/scene-video/${t}/${key}`;
  }
  if (dataDir && (await pathExists(join(dataDir, "frames", `${key}.png`)))) {
    result.frame = `${base}/scene-frame/${t}/${key}`;
  }
  if (await customFrameFile(key)) {
    result.custom = `${base}/custom-frame/${t}/${key}`;
  }
  if (typeof project.preview === "string" && containedIn(dir, project.preview)) {
    const encoded = project.preview
      .split("/")
      .filter(Boolean)
      .map((piece) => encodeURIComponent(piece))
      .join("/");
    result.preview = `${base}/p/${t}/${key}/${encoded}`;
  }
  return result;
}

async function serveSceneSources(response, key, token) {
  const body = JSON.stringify(await sceneSourcesFor(key, token));
  const headers = { "Content-Type": "application/json; charset=utf-8", "Content-Length": String(Buffer.byteLength(body)) };
  addCors(headers);
  headers["Cache-Control"] = "no-store";
  response.writeHead(200, headers);
  response.end(body);
}

async function loadUserProps() {
  userProps.clear();
  propsVersion = 0;
  if (!dataDir) return;
  try {
    const parsed = JSON.parse(await readFile(join(dataDir, "user-props.json"), "utf8"));
    if (parsed && typeof parsed === "object") {
      for (const [key, values] of Object.entries(parsed)) {
        if (values && typeof values === "object") userProps.set(key, values);
      }
    }
  } catch (error) {
    if (error.code !== "ENOENT") log(`读取壁纸属性覆盖失败：${error.message}`);
  }
}

async function saveUserProps() {
  if (!dataDir) return;
  const payload = JSON.stringify(Object.fromEntries(userProps));
  const target = await dataPath("user-props.json");
  const temp = `${target}.tmp`;
  await writeFile(temp, payload);
  await rename(temp, target);
}

const PRESET_SCHEMA = "hino-we/profile-preset@1";
const UPSTREAM_PRESET_SCHEMA = "dsh-we/profile-preset@1";
const CONFIG_CHOICES = {
  fit: ["cover", "contain", "center", "fill"],
  playbackRate: ["0.5", "0.75", "1", "1.25", "1.5", "2"],
  sceneFps: ["60", "30", "15"],
  switchTransition: ["cut", "fade", "push", "wipe", "iris", "zoom", "bars"],
  rotationInterval: ["1", "5", "15", "30", "60", "120", "360", "720", "1440"],
  rotationOrder: ["sequence", "random"],
};
const CONFIG_RANGES = {
  volume: [0, 100],
  pictureSlideSeconds: [0, 600],
  dim: [0, 80],
  panelAlpha: [40, 100],
  panelBlur: [0, 40],
  glassAlpha: [40, 100],
  glassBlur: [0, 40],
};
const CONFIG_FLAGS = ["mute", "paused", "flip", "rotationEnabled", "mediaAudio", "mediaNowPlaying", "mediaLyricsOnline", "glass"];
const CONFIG_TEXTS = ["selected", "extraRoots", "hiddenIds", "rotationIds"];

function nearestChoice(value, choices) {
  const target = Number(value);
  if (!Number.isFinite(target)) return null;
  let best = null;
  for (const choice of choices) {
    if (best === null || Math.abs(Number(choice) - target) < Math.abs(Number(best) - target)) best = choice;
  }
  return best;
}

/** 预设里的配置只按当前清单接受已知键与合法取值；其余进警告，不落盘。 */
function validateConfigPatch(input, warnings) {
  const patch = {};
  if (!input || typeof input !== "object") return patch;
  for (const [name, raw] of Object.entries(input)) {
    if (CONFIG_TEXTS.includes(name)) {
      if (typeof raw === "string") patch[name] = raw;
      else warnings.push(`配置 ${name} 类型不是字符串，已忽略`);
      continue;
    }
    if (CONFIG_FLAGS.includes(name)) {
      if (typeof raw === "boolean") patch[name] = raw;
      else warnings.push(`配置 ${name} 类型不是布尔值，已忽略`);
      continue;
    }
    if (CONFIG_RANGES[name]) {
      const num = Number(raw);
      const [min, max] = CONFIG_RANGES[name];
      if (Number.isFinite(num) && num >= min && num <= max) patch[name] = Math.round(num);
      else warnings.push(`配置 ${name} 取值 ${raw} 超出范围，已忽略`);
      continue;
    }
    if (CONFIG_CHOICES[name]) {
      const value = String(raw);
      if (CONFIG_CHOICES[name].includes(value)) patch[name] = value;
      else if (name === "playbackRate") {
        const nearest = nearestChoice(value, CONFIG_CHOICES.playbackRate);
        if (nearest) {
          patch[name] = nearest;
          warnings.push(`倍速 ${raw} 不是可用档位，取最接近的 ${nearest}×`);
        }
      } else warnings.push(`配置 ${name} 取值 ${raw} 不受支持，已忽略`);
      continue;
    }
    warnings.push(`未知配置项 ${name}，已忽略`);
  }
  return patch;
}

function base64UrlCandidates(file) {
  const encoded = Buffer.from(resolve(file), "utf8").toString("base64");
  return [encoded, encoded.replace(/\+/g, "-").replace(/\//g, "_"), encoded.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "")];
}

/** 上游 userProps 的键是入口文件绝对路径的 base64url，按候选键与工程主文件匹配。 */
function upstreamTokenIndex(items) {
  const index = new Map();
  for (const item of items) {
    const dir = sceneDirFor(item.key);
    if (!dir) continue;
    for (const file of [join(dir, item.file), join(dir, "project.json")]) {
      for (const token of base64UrlCandidates(file)) index.set(token, item.key);
    }
  }
  return index;
}

async function normalizePresetDocument(document) {
  if (!document || typeof document !== "object" || Array.isArray(document)) throw new Error("预设文件必须是 JSON 对象");
  const warnings = [];
  const items = (await enumerateWallpapers()).items;
  const byKey = new Map(items.map((item) => [item.key, item]));
  const byId = new Map(items.map((item) => [String(item.id), item]));
  const props = {};
  let config = {};
  const schema = String(document.$schema || "");
  if (schema === PRESET_SCHEMA) {
    config = validateConfigPatch(document.config, warnings);
    const wallpapers = document.wallpapers && typeof document.wallpapers === "object" ? document.wallpapers : {};
    for (const [key, entry] of Object.entries(wallpapers)) {
      if (!byKey.has(key)) {
        warnings.push(`预设中的壁纸 ${key} 不在当前清单，已跳过`);
        continue;
      }
      if (!entry || typeof entry !== "object" || !entry.props || typeof entry.props !== "object") continue;
      props[key] = entry.props;
    }
    if (config.selected && !byKey.has(config.selected)) {
      warnings.push("预设选择的壁纸不在当前清单，保持当前选择");
      delete config.selected;
    }
    if (config.hiddenIds) {
      config.hiddenIds = config.hiddenIds
        .split(",")
        .map((key) => key.trim())
        .filter((key) => byKey.has(key))
        .join(",");
    }
    if (config.rotationIds) {
      config.rotationIds = config.rotationIds
        .split(",")
        .map((key) => key.trim())
        .filter((key) => byKey.has(key))
        .join(",");
    }
    return { schema, config, props, warnings, items };
  }
  if (schema === UPSTREAM_PRESET_SCHEMA) {
    const values = document.values && typeof document.values === "object" ? document.values : null;
    if (!values) throw new Error("上游预设缺少 values 字段");
    const mapped = {};
    const shared = {};
    for (const name of ["pictureSlideSeconds", "playbackRate", "sceneLiveFps", "flip", "switchTransition", "objectFit", "videoVolume", "videoAudioEnabled", "rotationEnabled"]) {
      if (name in values) shared[name] = values[name];
    }
    if (typeof values.id === "string" && values.id) {
      const item = byId.get(values.id) || byKey.get(values.id);
      if (item) mapped.selected = item.key;
      else warnings.push(`上游预设选择的壁纸 ${values.id} 不在当前清单`);
    }
    if (Array.isArray(values.hiddenIds)) {
      mapped.hiddenIds = values.hiddenIds
        .map((id) => byId.get(String(id))?.key)
        .filter(Boolean)
        .join(",");
    }
    const group = Array.isArray(values.rotationGroups) ? values.rotationGroups[0] : null;
    if (group && Array.isArray(group.wallpaperIds)) {
      mapped.rotationIds = group.wallpaperIds
        .map((id) => byId.get(String(id))?.key)
        .filter(Boolean)
        .join(",");
      if (group.order === "random") mapped.rotationOrder = "random";
      if (Number.isFinite(Number(group.interval))) mapped.rotationInterval = nearestChoice(group.interval, CONFIG_CHOICES.rotationInterval);
    }
    if (shared.objectFit) mapped.fit = shared.objectFit;
    if (typeof shared.videoAudioEnabled === "boolean") mapped.mute = !shared.videoAudioEnabled;
    if (shared.videoVolume !== undefined) mapped.volume = shared.videoVolume;
    if (shared.playbackRate !== undefined) mapped.playbackRate = String(shared.playbackRate);
    if (shared.sceneLiveFps !== undefined) mapped.sceneFps = nearestChoice(shared.sceneLiveFps, CONFIG_CHOICES.sceneFps);
    if (shared.pictureSlideSeconds !== undefined) mapped.pictureSlideSeconds = shared.pictureSlideSeconds;
    if (typeof shared.flip === "boolean") mapped.flip = shared.flip;
    if (shared.switchTransition) mapped.switchTransition = shared.switchTransition;
    if (typeof shared.rotationEnabled === "boolean") mapped.rotationEnabled = shared.rotationEnabled;
    config = validateConfigPatch(mapped, warnings);
    if (config.selected && !byKey.has(config.selected)) delete config.selected;
    const tokens = upstreamTokenIndex(items);
    const upstreamProps = values.userProps && typeof values.userProps === "object" ? values.userProps : {};
    let matched = 0;
    for (const [token, entry] of Object.entries(upstreamProps)) {
      const key = tokens.get(token);
      if (!key || !entry || typeof entry !== "object") continue;
      props[key] = entry;
      matched += 1;
    }
    if (Object.keys(upstreamProps).length && !matched) {
      warnings.push("上游预设的壁纸属性键无法匹配当前工程，已跳过属性");
    }
    return { schema, config, props, warnings, items };
  }
  throw new Error(`不支持的预设格式：${schema || "缺少 $schema"}`);
}

/** 属性导入按目标工程的属性定义校验；未知属性进警告，不写坏数据。 */
async function validatePresetProps(normalized) {
  const warnings = [...normalized.warnings];
  const accepted = {};
  for (const [key, values] of Object.entries(normalized.props)) {
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project) {
      warnings.push(`壁纸 ${key} 不可读，属性已跳过`);
      continue;
    }
    const next = { ...(userProps.get(key) || {}) };
    let changed = false;
    for (const [name, value] of Object.entries(values || {})) {
      if (value === null) {
        delete next[name];
        changed = true;
        continue;
      }
      try {
        next[name] = validateOverride(project, name, value);
        changed = true;
      } catch (error) {
        warnings.push(`${key}/${name}：${error.message}`);
      }
    }
    if (changed) accepted[key] = filterKnownOverrides(project, next);
  }
  return { config: normalized.config, props: accepted, warnings };
}

async function buildPresetDocument() {
  const value = await enumerateWallpapers();
  const wallpapers = {};
  for (const item of value.items) {
    const props = userProps.get(item.key);
    if (!props || !Object.keys(props).length) continue;
    wallpapers[item.key] = { id: item.id, title: item.title, type: item.type, props };
  }
  return {
    $schema: PRESET_SCHEMA,
    version: 1,
    packageVersion: PACKAGE_VERSION,
    dataVersion: USER_DATA_VERSION,
    exportedAt: new Date().toISOString(),
    config: {
      selected: String(config.selected || ""),
      extraRoots: String(config.extraRoots || ""),
      fit: String(config.fit || "cover"),
      mute: config.mute !== false,
      volume: Number(config.volume) || 0,
      paused: config.paused === true,
      playbackRate: String(config.playbackRate || "1"),
      sceneFps: String(config.sceneFps || "60"),
      pictureSlideSeconds: Number(config.pictureSlideSeconds) || 0,
      flip: config.flip === true,
      switchTransition: String(config.switchTransition || "cut"),
      dim: Number(config.dim) || 0,
      panelAlpha: Number(config.panelAlpha ?? 82),
      panelBlur: Number(config.panelBlur ?? 14),
      glass: config.glass !== false,
      glassAlpha: Number(config.glassAlpha ?? 82),
      glassBlur: Number(config.glassBlur ?? 14),
      hiddenIds: String(config.hiddenIds || ""),
      rotationEnabled: config.rotationEnabled === true,
      rotationIds: String(config.rotationIds || ""),
      rotationInterval: String(config.rotationInterval || "30"),
      rotationOrder: String(config.rotationOrder || "sequence"),
      mediaAudio: config.mediaAudio !== false,
      mediaNowPlaying: config.mediaNowPlaying !== false,
      mediaLyricsOnline: config.mediaLyricsOnline === true,
    },
    wallpapers,
  };
}

function encodeRel(relPath) {
  return String(relPath || "")
    .split("/")
    .filter(Boolean)
    .map((piece) => encodeURIComponent(piece))
    .join("/");
}

const methods = {
  async initialize(params) {
    config = params.config && typeof params.config === "object" ? params.config : {};
    dataDir = String(params.dataDir || "");
    if (dataDir) {
      await mkdir(join(dataDir, "imports"), { recursive: true });
      await mkdir(join(dataDir, "exports"), { recursive: true });
      await rm(join(dataDir, "upload-tmp"), { recursive: true, force: true });
      await writeFile(
        join(dataDir, "user-data.json"),
        `${JSON.stringify({ plugin: "wallpaper-engine", version: USER_DATA_VERSION, packageVersion: PACKAGE_VERSION, updatedAt: new Date().toISOString() }, null, 2)}\n`,
        "utf8",
      ).catch(() => {});
    }
    await loadUserProps();
    return { ok: true, pluginId: params.pluginId, version: params.version, platform: process.platform, dataVersion: USER_DATA_VERSION };
  },
  async "config.changed"(params) {
    const next = params.config && typeof params.config === "object" ? params.config : {};
    if (next.extraRoots !== config.extraRoots) cachedList = null;
    config = next;
    if (dataDir) ensureMediaBridge().reconfigure(mediaFlags(next));
    return { ok: true };
  },
  async "wallpapers.list"(params) {
    if (params && params.force) cachedList = null;
    const value = await enumerateWallpapers();
    return value;
  },
  async "media.origin"() {
    if (!media) await startMediaServer();
    if (pendingDirs) {
      media.dirs = pendingDirs;
      pendingDirs = null;
    }
    return {
      origin: media.origin,
      token: issueCapability("surface"),
      mediaToken: issueCapability("media"),
      urlFor: "p/{token}/{key}/{path}",
    };
  },
  async "media.status"() {
    if (!dataDir) return { ok: false, reason: "media_data_dir_missing", enabled: false };
    return ensureMediaBridge().status();
  },
  async "media.spectrum"() {
    if (!dataDir) return { ok: false, reason: "media_data_dir_missing", bands: new Array(64).fill(0), level: 0, silent: true };
    return ensureMediaBridge().spectrum();
  },
  async "media.nowPlaying"() {
    if (!dataDir) return { ok: false, reason: "media_data_dir_missing", hasMedia: false };
    return ensureMediaBridge().nowPlaying();
  },
  async "media.control"(params) {
    const allowed = new Set(["play", "pause", "play-pause", "next", "previous"]);
    const action = String((params && params.action) || "");
    if (!allowed.has(action)) throw new Error(`不支持的媒体控制动作：${action || "(空)"}`);
    if (!dataDir) return { ok: false, reason: "media_data_dir_missing" };
    return ensureMediaBridge().control(action);
  },
  /** 每次切换壁纸都先吊销上一实例的 Scene/Web/导入能力，再签发本实例的能力。 */
  async "media.prepare"(params) {
    if (!media) await startMediaServer();
    if (pendingDirs) {
      media.dirs = pendingDirs;
      pendingDirs = null;
    }
    const key = String(params.key || "");
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project) throw new Error("壁纸工程不存在或不可读");
    if (!["scene", "web", "image", "video"].includes(project.type)) throw new Error(`壁纸类型 ${project.type} 暂不支持`);
    // 文件读取可能被并发请求交错；以客户端单调序号为准，旧请求后到只能作废，不能撤销新授权。
    if (!claimRenderLease(params.instance, params.seq)) return { stale: true, key, type: project.type };
    revokeRenderCapabilities();
    const session = randomBytes(8).toString("hex");
    const result = { origin: media.origin, key, session, type: project.type };
    if (project.type === "scene") {
      const sceneToken = issueCapability("scene", key);
      activeScene = { key, session, token: sceneToken, at: Date.now() };
      const sources = await sceneSourcesFor(key, sceneToken);
      result.url = `${media.origin}/live/${sceneToken}/index.html`;
      result.mediaBase = `${media.origin}/p/${sceneToken}/${key}/`;
      result.progress = `${media.origin}/progress/${sceneToken}/${key}`;
      result.capture = `${media.origin}/scene-frame/${sceneToken}/${key}`;
      result.sources = `${media.origin}/scene-sources/${sceneToken}/${key}`;
      result.sourcesData = sources;
      result.preview = sources.preview;
      result.fallbackVideo = sources.video;
      result.fallbackFrame = sources.frame;
      result.fallbackCustom = sources.custom;
      result.schemeColor = sources.schemeColor;
      result.props = userProps.get(key) || {};
      result.propsDefaults = Object.fromEntries(
        parseUserPropDefs(project, {})
          .filter((def) => def.default !== null)
          .map((def) => [def.name, def.default]),
      );
      return result;
    }
    if (project.type === "web") {
      const webToken = issueCapability("web", key);
      result.url = `${media.origin}/web/${webToken}/${key}/${encodeRel(project.file)}`;
      return result;
    }
    const mediaToken = issueCapability("surface");
    result.url = `${media.origin}/p/${mediaToken}/${key}/${encodeRel(project.file)}`;
    result.mediaBase = `${media.origin}/p/${mediaToken}/${key}/`;
    return result;
  },
  async "media.release"(params) {
    if (params && params.final === true) {
      revokeRenderCapabilities();
      return { ok: true };
    }
    if (claimRenderLease(params && params.instance, params && params.seq, true)) revokeRenderCapabilities();
    return { ok: true };
  },
  /**
   * 设置页导入的独立写能力；网页/Scene 渲染页永远拿不到它。
   * mode=wallpaper 是不绑定工程的导入能力（新壁纸还没有工程标识）。
   */
  async "media.importGrant"(params) {
    if (!media) await startMediaServer();
    if (String((params && params.mode) || "") === "wallpaper") {
      return { token: issueCapability("import", ""), mode: "wallpaper", origin: media.origin, urlFor: "upload/{id}" };
    }
    const key = String(params.key || "");
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project || project.type !== "scene") throw new Error("只有 Scene 工程可导入自定义回退画面");
    return { token: issueCapability("import", key), key };
  },
  async "media.transfer"() {
    return {
      transfers: transfers.map((entry) => ({ ...entry })),
      latest: [...latestTransfer.values()].map((entry) => ({ ...entry })),
      now: Date.now(),
    };
  },
  /** Scene 回退链的来源（作者内嵌视频 / 上次抓帧 / 自定义画面 / 作者预览）；只对该工程计算。 */
  async "scene.sources"(params) {
    const key = String(params.key || "");
    const session = String(params.session || "");
    if (!activeScene || activeScene.key !== key || activeScene.session !== session) throw new Error("Scene 来源请求已失效");
    return sceneSourcesFor(key, activeScene.token);
  },
  async "scene.report"(params) {
    const state = SCENE_STATES.has(params.state) ? params.state : "error";
    const key = String(params.key || "");
    const session = String(params.session || "");
    if (key) {
      if (!activeScene || activeScene.key !== key || activeScene.session !== session) throw new Error("过期 Scene 状态上报已拒绝");
    } else if (state !== "idle") {
      throw new Error("Scene 状态缺少工程标识");
    }
    const firstFrameMs = Number(params.firstFrameMs);
    sceneStatus = {
      key,
      state,
      source: String(params.source || ""),
      error: String(params.error || ""),
      firstFrameMs: Number.isFinite(firstFrameMs) ? firstFrameMs : null,
      at: Date.now(),
    };
    sceneStatusVersion += 1;
    return { ok: true, version: sceneStatusVersion };
  },
  async "scene.status"() {
    return { ...sceneStatus, version: sceneStatusVersion, retryToken, retryAt, now: Date.now() };
  },
  async "scene.retry"() {
    retryToken += 1;
    retryAt = Date.now();
    return { retryToken, retryAt };
  },
  async "props.get"(params) {
    const key = String(params.key || "");
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project) throw new Error("壁纸工程不存在或不可读");
    const defs = parseUserPropDefs(project, userProps.get(key) || {}, { filePrefix: entryDirPrefix(project.file) });
    return { key, version: propsVersion, defs, overrides: userProps.get(key) || {} };
  },
  async "props.snapshot"(params) {
    const key = String(params.key || "");
    return { key, version: propsVersion, overrides: userProps.get(key) || {} };
  },
  async "props.set"(params) {
    const key = String(params.key || "");
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project) throw new Error("壁纸工程不存在或不可读");
    const values = params.values && typeof params.values === "object" ? params.values : null;
    if (!values) throw new Error("缺少属性值");
    const next = { ...(userProps.get(key) || {}) };
    for (const [name, value] of Object.entries(values)) {
      if (value === null) {
        delete next[name];
        continue;
      }
      next[name] = validateOverride(project, name, value);
    }
    userProps.set(key, filterKnownOverrides(project, next));
    propsVersion += 1;
    await saveUserProps();
    return methods["props.snapshot"]({ key });
  },
  /** 恢复单个属性或整份属性覆盖；null/缺省 name 表示整份重置。 */
  async "props.reset"(params) {
    const key = String(params.key || "");
    const dir = sceneDirFor(key);
    const project = dir ? await readProject(dir) : null;
    if (!project) throw new Error("壁纸工程不存在或不可读");
    if (params.name === undefined || params.name === null || params.name === "") {
      userProps.delete(key);
    } else {
      const next = { ...(userProps.get(key) || {}) };
      delete next[String(params.name)];
      userProps.set(key, filterKnownOverrides(project, next));
    }
    propsVersion += 1;
    await saveUserProps();
    return methods["props.snapshot"]({ key });
  },
  async "imports.remove"(params) {
    return removeImported(String(params.key || ""));
  },
  /** 预设导出：单独返回数据文件，也提供写入插件数据目录 exports 的落盘副本。 */
  async "preset.export"() {
    return { document: await buildPresetDocument() };
  },
  async "preset.exportFile"() {
    if (!dataDir) throw new Error("插件数据目录不可用");
    const document = await buildPresetDocument();
    const dir = join(dataDir, "exports");
    await mkdir(dir, { recursive: true });
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const file = join(dir, `wallpaper-preset-${stamp}.json`);
    await writeFile(file, `${JSON.stringify(document, null, 2)}\n`, "utf8");
    return { ok: true, path: file, name: basename(file), document };
  },
  /**
   * 预设导入：只校验并返回配置补丁与属性覆盖。设置页先保存配置，成功后再调用
   * preset.commit 写入属性；配置保存失败时不能留下已应用的属性或误报成功。
   */
  async "preset.apply"(params) {
    const normalized = await normalizePresetDocument(params.document);
    const validated = await validatePresetProps(normalized);
    return { ok: true, config: validated.config, props: validated.props, warnings: validated.warnings };
  },
  /** 预设属性提交：只接受 preset.apply 返回的按壁纸属性对象。 */
  async "preset.commit"(params) {
    const props = params.props && typeof params.props === "object" ? params.props : {};
    let changed = false;
    for (const [key, values] of Object.entries(props)) {
      if (!values || typeof values !== "object" || Array.isArray(values)) throw new Error("预设属性格式不正确");
      if (Object.keys(values).length) userProps.set(String(key), values);
      else userProps.delete(String(key));
      changed = true;
    }
    if (changed) {
      propsVersion += 1;
      await saveUserProps();
    }
    return { ok: true, changed };
  },
  async shutdown() {
    if (mediaBridge) {
      mediaBridge.stop();
      mediaBridge = null;
    }
    if (media) {
      media.server.close();
      media = null;
    }
    revokeRenderCapabilities();
    capabilities.clear();
    return { ok: true };
  },
};

createInterface({ input: process.stdin }).on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    log("收到非 JSON 输入，已忽略。");
    return;
  }
  if (typeof message.id !== "number") {
    if (message.method === "shutdown") {
      if (mediaBridge) mediaBridge.stop();
      if (media) media.server.close();
      process.exit(0);
    }
    const notify = methods[message.method];
    if (!notify) return;
    const params = message.params && typeof message.params === "object" ? message.params : {};
    Promise.resolve()
      .then(() => notify(params))
      .catch((error) => log(`通知 ${message.method} 失败：${error.message || error}`));
    return;
  }
  const handler = methods[message.method];
  if (!handler) {
    send({ jsonrpc: "2.0", id: message.id, error: { code: -32601, message: `未知方法：${message.method}` } });
    return;
  }
  const params = message.params && typeof message.params === "object" ? message.params : {};
  Promise.resolve()
    .then(() => handler(params))
    .then(
      (result) => {
        send({ jsonrpc: "2.0", id: message.id, result });
        if (message.method === "shutdown") setTimeout(() => process.exit(0), 40);
      },
      (error) => {
        send({ jsonrpc: "2.0", id: message.id, error: { code: -32000, message: String((error && error.message) || error) } });
      },
    );
});

process.on("uncaughtException", (error) => {
  log(`未捕获异常：${error.stack || error.message}`);
  process.exit(1);
});

process.on("exit", () => {
  if (mediaBridge) mediaBridge.stop();
});

log(`壁纸插件后台已启动，数据目录：${dataDir || "未提供"}`);
