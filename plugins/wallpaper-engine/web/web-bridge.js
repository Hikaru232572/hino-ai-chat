/**
 * 注入网页壁纸文档的宿主桥（经典脚本，由服务端内联到 HTML）。
 *
 * 只接受父渲染页的 postMessage；把宿主控制面落到 webwallgl shim 已安装的
 * `__weApplyProps` / `__weSetPaused` / `__weSetVolume` / `__weSetFps` /
 * `__wePushAudio` / `__wePushPointer`。属性、音频与指针都走同一条固定事件通道。
 */
(() => {
  const post = (op, extra) => {
    try {
      parent.postMessage({ __hinoWe: 1, op, ...extra }, "*");
    } catch {
      /* 父页不存在时忽略 */
    }
  };

  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.__hinoWe !== 1 || event.source !== parent) return;
    switch (data.op) {
      case "props":
        if (window.__weApplyProps) window.__weApplyProps(data.props || {});
        break;
      case "paused":
        if (window.__weSetPaused) window.__weSetPaused(Boolean(data.value));
        break;
      case "volume":
        if (window.__weSetVolume) window.__weSetVolume(Number(data.value) || 0);
        break;
      case "fps":
        if (window.__weSetFps) window.__weSetFps(Number(data.value) || 60);
        break;
      case "audio":
        if (window.__wePushAudio) {
          // WebWallGL 的音频监听器接收 128 个归一值（前 64 左声道、后 64 右声道）。
          // 背景页优先投递单条 128 值数组；保留旧的 [左, 右] 通道形式以兼容已有探针。
          const raw = Array.isArray(data.channels) ? data.channels : [];
          let flat = new Float32Array(0);
          if (raw.length === 1 && (Array.isArray(raw[0]) || raw[0] instanceof Float32Array)) {
            flat = Float32Array.from(raw[0]);
          } else if (raw.length === 2 && (Array.isArray(raw[0]) || raw[0] instanceof Float32Array)) {
            const left = raw[0];
            const right = raw[1];
            flat = new Float32Array(Math.min(left.length, 64) + Math.min(right.length, 64));
            for (let index = 0; index < Math.min(left.length, 64); index += 1) flat[index] = Number(left[index]) || 0;
            for (let index = 0; index < Math.min(right.length, 64); index += 1) flat[64 + index] = Number(right[index]) || 0;
          } else {
            flat = Float32Array.from(raw.map((value) => Number(value) || 0));
          }
          window.__wePushAudio(flat);
        }
        break;
      case "media":
        if (window.__wePushMedia && data.event && typeof data.event.op === "string") {
          window.__wePushMedia(data.event);
        }
        break;
      case "pointer":
        if (window.__wePushPointer) {
          window.__wePushPointer(Number(data.u) || 0, Number(data.v) || 0, Number(data.buttons) || 0, Number(data.mods) || 0);
        }
        break;
      default:
        break;
    }
  });

  window.addEventListener("error", (event) => {
    post("error", { message: String((event && event.message) || event) });
  });

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", () => post("dom", {}), { once: true });
  } else {
    post("dom", {});
  }
})();
