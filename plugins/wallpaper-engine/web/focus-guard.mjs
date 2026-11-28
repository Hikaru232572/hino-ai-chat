/**
 * 网页壁纸的帧级 / 元素级夺焦围栏（经典脚本源码，注入进壁纸文档）。
 *
 * 移植自 dsh-plugin-wallpaper-engine 1.4.2（提交 17f659a，MIT）的 `lib/we-focus-guard.js`。
 * 只保留可独立注入的安装函数；不引用模块作用域、不抛异常，失败只体现为 installed=false。
 */
export function focusGuardSource() {
  return `(${focusGuardInstall.toString()})();`;
}

function focusGuardInstall() {
  var w = window;
  if (w.__weFocusGuard) return;
  var guard = {
    calls: 0, blocked: 0, allowed: 0, installed: false, allow: false,
    elCalls: 0, elAllowed: 0, elBlocked: 0, elInstalled: false, svgInstalled: false,
    gestureAt: 0, gestureWindowMs: 1000, gestureIgnored: 0, injectDepth: 0,
    elLastBlockedAt: 0, elLastBlockedStack: "",
  };
  w.__weFocusGuard = guard;

  var raw = null;
  try { raw = w.focus; } catch { raw = null; }
  if (typeof raw === "function") {
    var patched = function () {
      guard.calls += 1;
      if (guard.allow) { guard.allowed += 1; return raw.apply(w, arguments); }
      guard.blocked += 1;
      return undefined;
    };
    try { w.focus = patched; } catch { /* 交给 defineProperty */ }
    if (w.focus !== patched) {
      try { Object.defineProperty(w, "focus", { configurable: true, writable: true, value: patched }); } catch { /* 记账即可 */ }
    }
    guard.installed = w.focus === patched;
  }

  try {
    var doc = w.document;
    var mark = function (ev) {
      if (guard.injectDepth > 0 || (ev && ev.isTrusted === true)) { guard.gestureAt = Date.now(); return; }
      guard.gestureIgnored += 1;
    };
    var names = ["pointerdown", "mousedown", "touchstart", "keydown"];
    var i;
    try {
      var rawPush = w.__wePushPointer;
      if (typeof rawPush === "function" && rawPush.__weFocusGuardWrapped !== true) {
        var wrappedPush = function () {
          guard.injectDepth += 1;
          try { return rawPush.apply(this, arguments); } finally { guard.injectDepth -= 1; }
        };
        wrappedPush.__weFocusGuardWrapped = true;
        w.__wePushPointer = wrappedPush;
      }
    } catch { /* 合成点击按自派手势处理 */ }
    for (i = 0; i < names.length; i++) {
      try { w.addEventListener(names[i], mark, true); } catch { /* 少一个手势源不影响围栏 */ }
    }
    var fenceElementProto = function (proto, installedKey) {
      if (!doc || !proto || typeof proto.focus !== "function") return false;
      var rawEl = proto.focus;
      var elPatched = function () {
        guard.elCalls += 1;
        var win = guard.gestureWindowMs > 0 ? guard.gestureWindowMs : 1000;
        var fresh = guard.gestureAt > 0 && (Date.now() - guard.gestureAt) <= win;
        if (guard.allow || fresh) { guard.elAllowed += 1; return rawEl.apply(this, arguments); }
        guard.elBlocked += 1;
        guard.elLastBlockedAt = Date.now();
        try {
          guard.elLastBlockedStack = String(new Error().stack || "").split("\n").slice(0, 4).join(" | ");
        } catch { /* 栈拿不到就算了 */ }
        return;
      };
      try { proto.focus = elPatched; } catch { /* 交给 defineProperty */ }
      if (proto.focus !== elPatched) {
        try { Object.defineProperty(proto, "focus", { configurable: true, writable: true, value: elPatched }); } catch { /* 记账即可 */ }
      }
      guard[installedKey] = proto.focus === elPatched;
      return guard[installedKey];
    };
    if (w.HTMLElement && w.HTMLElement.prototype) fenceElementProto(w.HTMLElement.prototype, "elInstalled");
    if (w.SVGElement && w.SVGElement.prototype) fenceElementProto(w.SVGElement.prototype, "svgInstalled");
  } catch { /* 元素级整体装不上：帧级那一半仍然有效 */ }
}
