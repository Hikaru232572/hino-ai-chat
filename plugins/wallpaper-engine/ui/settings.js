(() => {
  const root = document.documentElement;
  const grid = document.getElementById("grid");
  const summary = document.getElementById("summary");
  const rootsBox = document.getElementById("roots");
  const errorsBox = document.getElementById("errors");
  const status = document.getElementById("status");
  const refresh = document.getElementById("refresh");
  const save = document.getElementById("save");
  const search = document.getElementById("search");
  const unsupported = document.getElementById("unsupported");
  const showHidden = document.getElementById("showHidden");
  const typeFilter = document.getElementById("typeFilter");
  let dirty = false;

  const typeLabels = {
    image: "图片",
    video: "视频",
    web: "Web",
    scene: "Scene",
    application: "Application",
  };

  let config = {};
  let origin = "";
  let token = "";
  let items = [];
  let scenePollTimer = 0;
  const picked = new Set();

  const sceneLabels = {
    loading: "正在装配",
    live: "实时渲染",
    fallback: "回退画面",
    error: "渲染失败",
    idle: "等待选择",
  };
  const sourceLabels = {
    live: "实时渲染",
    video: "作者内嵌视频",
    frame: "上次成功画面",
    custom: "自定义画面",
    empty: "空状态（没有可用画面）",
    pending: "正在准备回退画面",
  };

  const mediaUrl = (key, relPath) => {
    const encoded = String(relPath || "")
      .split("/")
      .filter(Boolean)
      .map((piece) => encodeURIComponent(piece))
      .join("/");
    return `${origin}/p/${token}/${key}/${encoded}`;
  };

  const setStatus = (text) => {
    status.textContent = text;
  };

  const listOf = (raw) =>
    String(raw || "")
      .split(",")
      .map((key) => key.trim())
      .filter(Boolean);

  const hiddenKeys = () => listOf(config.hiddenIds);
  const rotationKeys = () => listOf(config.rotationIds);
  const selectedItem = () => items.find((item) => item.key === String(config.selected || ""));

  const applyInputs = () => {
    document.getElementById("fit").value = String(config.fit || "cover");
    document.getElementById("mute").checked = config.mute !== false;
    document.getElementById("volume").value = String(Number(config.volume) || 0);
    document.getElementById("paused").checked = config.paused === true;
    document.getElementById("playbackRate").value = String(config.playbackRate ?? 1);
    document.getElementById("sceneFps").value = String(config.sceneFps ?? 60);
    document.getElementById("pictureSlideSeconds").value = String(Number(config.pictureSlideSeconds) || 0);
    document.getElementById("flip").checked = config.flip === true;
    document.getElementById("switchTransition").value = String(config.switchTransition || "cut");
    document.getElementById("dim").value = String(Number(config.dim) || 0);
    document.getElementById("glass").checked = config.glass !== false;
    document.getElementById("panelAlpha").value = String(config.glass !== false ? config.panelAlpha ?? 82 : config.glassAlpha ?? 82);
    document.getElementById("panelBlur").value = String(config.glass !== false ? config.panelBlur ?? 14 : config.glassBlur ?? 14);
    document.getElementById("extraRoots").value = String(config.extraRoots || "");
    document.getElementById("rotationEnabled").checked = config.rotationEnabled === true;
    document.getElementById("rotationInterval").value = String(config.rotationInterval || "30");
    document.getElementById("rotationOrder").value = String(config.rotationOrder || "sequence");
    document.getElementById("mediaAudio").checked = config.mediaAudio !== false;
    document.getElementById("mediaNowPlaying").checked = config.mediaNowPlaying !== false;
    document.getElementById("mediaLyricsOnline").checked = config.mediaLyricsOnline === true;
    syncGlass();
    syncOutputs();
  };

  /** 玻璃开关只影响侧栏与输入框的宿主外观参数；关闭时滑杆保留用户值，保存为 100% / 0。 */
  const syncGlass = () => {
    const on = document.getElementById("glass").checked;
    document.getElementById("panelAlpha").disabled = !on;
    document.getElementById("panelBlur").disabled = !on;
    document.getElementById("glassNote").hidden = on;
  };

  const syncOutputs = () => {
    const glassOn = document.getElementById("glass").checked;
    for (const key of ["volume", "dim"]) {
      document.getElementById(`${key}Out`).textContent = document.getElementById(key).value;
    }
    document.getElementById("panelAlphaOut").textContent = glassOn ? document.getElementById("panelAlpha").value : "100";
    document.getElementById("panelBlurOut").textContent = glassOn ? document.getElementById("panelBlur").value : "0";
    document.getElementById("pictureSlideSecondsOut").textContent = document.getElementById("pictureSlideSeconds").value;
  };

  const syncPicked = () => {
    document.getElementById("pickedCount").textContent = `已选 ${picked.size} 项`;
  };

  const togglePick = (key, on) => {
    if (on) picked.add(key);
    else picked.delete(key);
    syncPicked();
  };

  const visibleItems = () => {
    const query = search.value.trim().toLocaleLowerCase();
    const type = typeFilter.value;
    const hidden = new Set(hiddenKeys());
    return items.filter((item) => {
      if (!item.supported && !unsupported.checked) return false;
      if (type && item.type !== type) return false;
      if (hidden.has(item.key) && !showHidden.checked) return false;
      if (!query) return true;
      return (
        item.title.toLocaleLowerCase().includes(query) ||
        (typeLabels[item.type] || item.type).toLocaleLowerCase().includes(query)
      );
    });
  };

  const renderGrid = () => {
    grid.replaceChildren();
    root.dataset.list = "ok";
    root.dataset.count = String(items.length);
    const visible = visibleItems();
    root.dataset.visible = String(visible.length);
    if (!visible.length) {
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent =
        items.length
          ? "没有匹配的可用壁纸。可清除搜索、类型或隐藏筛选。"
          : "没有找到壁纸。请订阅创意工坊壁纸，或在下方填写额外壁纸目录。";
      grid.append(empty);
      return;
    }
    const selected = String(config.selected || "");
    const hidden = new Set(hiddenKeys());
    for (const item of visible) {
      const card = document.createElement("div");
      card.className = "card";
      card.dataset.key = item.key;
      card.dataset.type = item.type;
      card.tabIndex = 0;
      card.setAttribute("role", "button");
      if (item.imported) card.dataset.imported = "1";
      if (hidden.has(item.key)) card.dataset.hidden = "1";
      if (item.key === selected) card.classList.add("active");
      if (!item.supported) {
        card.classList.add("unsupported");
        card.setAttribute("aria-disabled", "true");
      }
      card.title = item.unsupportedReason || item.title;

      const pick = document.createElement("input");
      pick.type = "checkbox";
      pick.className = "pick";
      pick.checked = picked.has(item.key);
      pick.setAttribute("aria-label", `选择 ${item.title}`);
      pick.addEventListener("click", (event) => event.stopPropagation());
      pick.addEventListener("change", () => togglePick(item.key, pick.checked));

      const thumb = document.createElement("span");
      thumb.className = "thumb";
      if (item.schemeColor) thumb.style.background = item.schemeColor;
      if (item.preview && origin) {
        if (item.type === "video") {
          const video = document.createElement("video");
          video.muted = true;
          video.preload = "metadata";
          video.src = mediaUrl(item.key, item.preview);
          thumb.append(video);
        } else {
          const image = document.createElement("img");
          image.alt = "";
          image.loading = "lazy";
          image.src = mediaUrl(item.key, item.preview);
          image.addEventListener("error", () => image.remove(), { once: true });
          thumb.append(image);
        }
      } else {
        thumb.textContent = typeLabels[item.type] || item.type;
      }

      const badge = document.createElement("span");
      badge.className = `badge ${item.supported ? "" : "unsupported"}`.trim();
      badge.textContent = `${typeLabels[item.type] || item.type}${item.imported ? " · 导入" : ""}${item.supported ? "" : " · 不支持"}`;
      thumb.append(badge);

      const title = document.createElement("span");
      title.className = "card-title";
      title.textContent = item.title;

      card.append(pick, thumb, title);
      const choose = () => {
        if (!item.supported) return;
        config.selected = item.key;
        for (const node of grid.querySelectorAll(".card")) {
          node.classList.toggle("active", node.dataset.key === item.key);
        }
        root.dataset.selected = item.key;
        dirty = true;
        root.dataset.saved = "0";
        setStatus(`已选择 ${item.title}，保存后生效；双击卡片可立即播放。`);
        void openProperties();
      };
      card.addEventListener("click", choose);
      card.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          choose();
        }
      });
      card.addEventListener("dblclick", () => {
        if (!item.supported) return;
        void applyConfigPatch({ selected: item.key }, `已播放 ${item.title}。`);
      });
      grid.append(card);
    }
  };

  const renderRoots = (data) => {
    rootsBox.replaceChildren();
    for (const entry of data.roots || []) {
      const tag = document.createElement("span");
      tag.textContent = `${entry.path}（${entry.entries}）`;
      tag.title = entry.kind;
      rootsBox.append(tag);
    }
    const errors = data.errors || [];
    if (errors.length) {
      errorsBox.hidden = false;
      errorsBox.textContent = errors.join("；");
    } else {
      errorsBox.hidden = true;
      errorsBox.textContent = "";
    }
    summary.textContent = `共 ${data.items?.length ?? 0} 项 · ${data.roots?.length ?? 0} 个扫描目录`;
  };

  const renderRotation = () => {
    const box = document.getElementById("rotationList");
    box.replaceChildren();
    const ordered = rotationKeys();
    root.dataset.rotationIds = ordered.join(",");
    root.dataset.rotationCount = String(ordered.length);
    if (!ordered.length) {
      const empty = document.createElement("li");
      empty.className = "empty";
      empty.textContent = "轮播列表为空。在壁纸库中勾选后点击「加入轮播」。";
      box.append(empty);
      return;
    }
    ordered.forEach((key, index) => {
      const item = items.find((entry) => entry.key === key);
      const row = document.createElement("li");
      row.dataset.key = key;
      const label = document.createElement("span");
      label.textContent = `${index + 1}. ${item ? item.title : key}${item ? "" : "（不在当前清单）"}`;
      const controls = document.createElement("span");
      controls.className = "rotation-controls";
      const up = document.createElement("button");
      up.type = "button";
      up.textContent = "↑";
      up.title = "上移";
      up.disabled = index === 0;
      up.addEventListener("click", () => void moveRotation(index, -1));
      const down = document.createElement("button");
      down.type = "button";
      down.textContent = "↓";
      down.title = "下移";
      down.disabled = index === ordered.length - 1;
      down.addEventListener("click", () => void moveRotation(index, 1));
      const remove = document.createElement("button");
      remove.type = "button";
      remove.textContent = "✕";
      remove.title = "移出轮播";
      remove.addEventListener("click", () => void applyConfigPatch({ rotationIds: ordered.filter((k) => k !== key).join(",") }, "已移出轮播。"));
      controls.append(up, down, remove);
      row.append(label, controls);
      box.append(row);
    });
  };

  const moveRotation = async (index, delta) => {
    const ordered = rotationKeys();
    const target = index + delta;
    if (target < 0 || target >= ordered.length) return;
    [ordered[index], ordered[target]] = [ordered[target], ordered[index]];
    await applyConfigPatch({ rotationIds: ordered.join(",") }, "轮播顺序已更新。");
  };

  const rotationCandidates = () => {
    const hidden = new Set(hiddenKeys());
    return rotationKeys().filter((key) => {
      const item = items.find((entry) => entry.key === key);
      return item && item.supported && !hidden.has(key);
    });
  };

  const nextRotationKey = () => {
    const candidates = rotationCandidates();
    if (!candidates.length) return "";
    const current = String(config.selected || "");
    if (String(config.rotationOrder || "sequence") === "random") {
      const others = candidates.filter((key) => key !== current);
      return others.length ? others[Math.floor(Math.random() * others.length)] : candidates[0];
    }
    const index = candidates.indexOf(current);
    return candidates[(index + 1) % candidates.length];
  };

  const selectedSceneItem = () => {
    const item = selectedItem();
    return item && item.type === "scene" ? item : null;
  };

  /** 设置页只读插件后台维护的 Scene 运行时状态：当前来源与失败原因由背景页上报。 */
  const refreshSceneStatus = async () => {
    const panel = document.getElementById("scenePanel");
    const item = selectedSceneItem();
    if (!item || !origin) {
      panel.hidden = true;
      return;
    }
    panel.hidden = false;
    try {
      const status = await window.hino.request("server.call", { method: "scene.status", params: {} });
      const current = status.key === item.key ? status : { state: "idle", source: "", error: "", firstFrameMs: null };
      const stateText = sceneLabels[current.state] || current.state;
      const sourceText = sourceLabels[current.source] || (current.source ? current.source : "—");
      const frame = Number(current.firstFrameMs);
      document.getElementById("sceneState").textContent =
        `状态：${stateText} · 当前来源：${sourceText}` +
        (Number.isFinite(frame) && frame > 0 ? ` · 首帧 ${Math.round(frame)}ms` : "");
      document.getElementById("sceneError").textContent = current.error ? `失败原因：${current.error}` : "";
      root.dataset.scene = current.state;
      root.dataset.sceneSource = current.source || "";
      root.dataset.sceneError = current.error || "";
      root.dataset.sceneKey = item.key;
    } catch (error) {
      document.getElementById("sceneState").textContent = `读取渲染状态失败：${String((error && error.message) || error)}`;
    }
  };

  const startScenePolling = () => {
    if (scenePollTimer) return;
    scenePollTimer = window.setInterval(() => void refreshSceneStatus(), 1000);
  };

  const retryScene = async () => {
    const button = document.getElementById("sceneRetry");
    button.disabled = true;
    try {
      await window.hino.request("server.call", { method: "scene.retry", params: {} });
      setStatus("已请求重试当前 Scene，等待背景重新装配。");
      root.dataset.retry = "1";
    } catch (error) {
      setStatus(`重试请求失败：${String((error && error.message) || error)}`);
      root.dataset.retry = "0";
    } finally {
      window.setTimeout(() => {
        button.disabled = false;
      }, 800);
    }
  };

  /** 自定义回退画面走插件 loopback 的原始字节接口，避免把大图塞进 JSON-RPC。 */
  const importCustomFrame = async (file) => {
    const note = document.getElementById("customFrameNote");
    const item = selectedSceneItem();
    if (!item || !origin) {
      note.textContent = "请先保存并选择 Scene 壁纸。";
      return;
    }
    if (!["image/png", "image/jpeg", "image/webp"].includes(file.type)) {
      note.textContent = "只支持 PNG / JPEG / WebP。";
      return;
    }
    if (file.size > 24 * 1024 * 1024) {
      note.textContent = "图片超过 24MB，未导入。";
      return;
    }
    note.textContent = "正在导入…";
    try {
      const grant = await window.hino.request("server.call", {
        method: "media.importGrant",
        params: { key: item.key },
      });
      const response = await fetch(`${origin}/custom-frame/${grant.token}/${item.key}`, {
        method: "POST",
        headers: { "Content-Type": file.type },
        body: file,
      });
      if (!response.ok) throw new Error((await response.text()) || `HTTP ${response.status}`);
      await window.hino.request("server.call", { method: "scene.retry", params: {} });
      note.textContent = "已导入并请求重试。";
      root.dataset.customFrame = "1";
    } catch (error) {
      note.textContent = `导入失败：${String((error && error.message) || error)}`;
      root.dataset.customFrame = "0";
    }
  };

  /** 自定义壁纸导入：分段写临时文件，成功后由后台落成普通壁纸工程。 */
  const importMedia = async (file, kind) => {
    const note = document.getElementById("importNote");
    const limit = kind === "video" ? 512 : 32;
    if (file.size > limit * 1024 * 1024) {
      note.textContent = `文件超过 ${limit}MB，未导入。`;
      root.dataset.import = "oversize";
      return;
    }
    const total = file.size;
    const id = `imp-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    root.dataset.import = "start";
    root.dataset.importProgress = "0";
    note.textContent = `正在导入 ${file.name}… 0%`;
    let grant = null;
    try {
      grant = await window.hino.request("server.call", {
        method: "media.importGrant",
        params: { mode: "wallpaper" },
      });
      const base = `${grant.origin || origin}/upload/${grant.token}/${id}`;
      const chunk = 4 * 1024 * 1024;
      let offset = 0;
      while (offset < total) {
        const end = Math.min(offset + chunk, total);
        const response = await fetch(`${base}?kind=${kind}&offset=${offset}&size=${total}`, {
          method: "POST",
          body: file.slice(offset, end),
        });
        if (!response.ok) throw new Error((await response.text()) || `HTTP ${response.status}`);
        offset = end;
        const percent = Math.round((offset * 100) / total);
        root.dataset.importProgress = String(percent);
        note.textContent = `正在导入 ${file.name}… ${percent}%`;
      }
      const final = await fetch(`${base}?final=1&name=${encodeURIComponent(file.name)}`, { method: "POST" });
      if (!final.ok) throw new Error((await final.text()) || `HTTP ${final.status}`);
      const result = await final.json();
      root.dataset.import = "ok";
      root.dataset.importKey = result.key;
      note.textContent = `已导入 ${result.name}（${typeLabels[result.type] || result.type}）。`;
      await load(true);
    } catch (error) {
      if (grant) {
        await fetch(`${grant.origin || origin}/upload/${grant.token}/${id}?abort=1`, { method: "POST" }).catch(() => {});
      }
      root.dataset.import = "error";
      note.textContent = `导入失败：${String((error && error.message) || error)}`;
    }
  };

  const rgbToHex = (value) => {
    const parts = String(value || "")
      .trim()
      .split(/\s+/)
      .map(Number);
    const channel = (n) => Math.max(0, Math.min(255, Math.round(n)));
    if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return "#000000";
    return `#${parts.map((n) => channel(n).toString(16).padStart(2, "0")).join("")}`;
  };

  const hexToRgb = (hex) => {
    const raw = String(hex).replace("#", "");
    return `${parseInt(raw.slice(0, 2), 16)} ${parseInt(raw.slice(2, 4), 16)} ${parseInt(raw.slice(4, 6), 16)}`;
  };

  const setProp = async (key, name, value) => {
    try {
      await window.hino.request("server.call", { method: "props.set", params: { key, values: { [name]: value } } });
      root.dataset.props = "updated";
      setStatus(`已更新属性 ${name}。`);
      await openProperties();
    } catch (error) {
      root.dataset.props = "error";
      setStatus(`属性更新失败：${String((error && error.message) || error)}`);
    }
  };

  const resetProp = async (key, name) => {
    try {
      await window.hino.request("server.call", { method: "props.reset", params: { key, name } });
      root.dataset.props = "reset";
      setStatus(`已恢复默认：${name}。`);
      await openProperties();
    } catch (error) {
      root.dataset.props = "error";
      setStatus(`恢复默认失败：${String((error && error.message) || error)}`);
    }
  };

  const renderProps = (key, defs) => {
    const list = document.getElementById("propsList");
    list.replaceChildren();
    root.dataset.propsCount = String(defs.length);
    if (!defs.length) {
      const empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = "这张壁纸没有可编辑的属性。";
      list.append(empty);
      return;
    }
    for (const def of defs) {
      const row = document.createElement("div");
      row.className = "prop-row";
      row.dataset.name = def.name;
      row.dataset.type = def.ptype;
      if (def.overridden) row.dataset.overridden = "1";
      const label = document.createElement("span");
      label.className = "prop-label";
      label.textContent = def.text;
      label.title = `${def.name}${def.overridden ? "（已修改）" : ""}`;
      const control = document.createElement("span");
      control.className = "prop-control";
      const send = (value) => void setProp(key, def.name, value);

      if (def.ptype === "bool") {
        const input = document.createElement("input");
        input.type = "checkbox";
        input.checked = def.value === true;
        input.addEventListener("change", () => send(input.checked));
        control.append(input);
      } else if (def.ptype === "color") {
        const input = document.createElement("input");
        input.type = "color";
        input.value = rgbToHex(def.value);
        input.addEventListener("change", () => send(hexToRgb(input.value)));
        control.append(input);
      } else if (def.ptype === "slider") {
        const input = document.createElement("input");
        input.type = "range";
        input.min = String(Number.isFinite(def.min) ? def.min : 0);
        input.max = String(Number.isFinite(def.max) ? def.max : 100);
        input.step = String(Number.isFinite(def.step) && def.step > 0 ? def.step : 1);
        input.value = String(Number.isFinite(Number(def.value)) ? Number(def.value) : 0);
        const out = document.createElement("output");
        out.textContent = input.value;
        input.addEventListener("input", () => {
          out.textContent = input.value;
        });
        input.addEventListener("change", () => send(Number(input.value)));
        control.append(input, out);
      } else if (def.ptype === "combo" && Array.isArray(def.options) && def.options.length) {
        const input = document.createElement("select");
        def.options.forEach((option) => {
          const node = document.createElement("option");
          node.value = String(option.value);
          node.textContent = option.label;
          input.append(node);
        });
        const match = def.options.findIndex((option) => String(option.value) === String(def.value));
        input.selectedIndex = match >= 0 ? match : 0;
        input.addEventListener("change", () => send(def.options[input.selectedIndex].value));
        control.append(input);
      } else {
        const input = document.createElement("input");
        input.type = "text";
        input.spellcheck = false;
        input.value = def.value === null || def.value === undefined ? "" : String(def.value);
        input.addEventListener("change", () => send(input.value));
        control.append(input);
      }

      const reset = document.createElement("button");
      reset.type = "button";
      reset.className = "prop-reset";
      reset.textContent = "恢复默认";
      reset.disabled = !def.overridden;
      reset.addEventListener("click", () => void resetProp(key, def.name));
      row.append(label, control, reset);
      list.append(row);
    }
  };

  const openProperties = async () => {
    const panel = document.getElementById("propsPanel");
    const item = selectedItem();
    if (!item || !item.supported || !["scene", "web"].includes(item.type)) {
      panel.hidden = true;
      return;
    }
    try {
      const data = await window.hino.request("server.call", { method: "props.get", params: { key: item.key } });
      panel.hidden = false;
      document.getElementById("propsTitle").textContent = `${item.title} · 属性`;
      root.dataset.propsKey = item.key;
      renderProps(item.key, data.defs || []);
    } catch (error) {
      panel.hidden = true;
      root.dataset.props = "error";
      setStatus(`读取属性失败：${String((error && error.message) || error)}`);
    }
  };

  const resetAllProps = async () => {
    const item = selectedItem();
    if (!item || !["scene", "web"].includes(item.type)) return;
    try {
      await window.hino.request("server.call", { method: "props.reset", params: { key: item.key } });
      root.dataset.props = "reset-all";
      setStatus("已恢复全部属性默认值。");
      await openProperties();
    } catch (error) {
      root.dataset.props = "error";
      setStatus(`恢复默认失败：${String((error && error.message) || error)}`);
    }
  };

  const applyConfigPatch = async (patch, message) => {
    try {
      await window.hino.request("config.save", { values: patch });
      config = { ...config, ...patch };
      root.dataset.saved = "1";
      setStatus(message);
      applyInputs();
      renderGrid();
      renderRotation();
      return true;
    } catch (error) {
      root.dataset.saved = "0";
      setStatus(`保存失败：${String((error && error.message) || error)}`);
      return false;
    }
  };

  const pickedKeys = () => [...picked];

  const playSelected = async () => {
    const keys = pickedKeys();
    if (keys.length !== 1) {
      setStatus("请勾选一张壁纸后点击「播放所选」。");
      return;
    }
    const item = items.find((entry) => entry.key === keys[0]);
    if (!item || !item.supported) {
      setStatus("所选壁纸不可播放。");
      return;
    }
    await applyConfigPatch({ selected: item.key }, `已播放 ${item.title}。`);
  };

  const addToRotation = async () => {
    const keys = pickedKeys().filter((key) => items.some((item) => item.key === key && item.supported));
    if (!keys.length) {
      setStatus("请先勾选可播放的壁纸。");
      return;
    }
    const merged = rotationKeys();
    for (const key of keys) if (!merged.includes(key)) merged.push(key);
    await applyConfigPatch({ rotationIds: merged.join(",") }, `已加入轮播：${keys.length} 张。`);
  };

  const removeFromRotation = async () => {
    const keys = pickedKeys();
    if (!keys.length) {
      setStatus("请先勾选要移出的壁纸。");
      return;
    }
    const merged = rotationKeys().filter((key) => !keys.includes(key));
    await applyConfigPatch({ rotationIds: merged.join(",") }, `已移出轮播：${keys.length} 张。`);
  };

  const hidePicked = async () => {
    const keys = pickedKeys();
    if (!keys.length) {
      setStatus("请先勾选要隐藏的壁纸。");
      return;
    }
    const merged = hiddenKeys();
    for (const key of keys) if (!merged.includes(key)) merged.push(key);
    await applyConfigPatch({ hiddenIds: merged.join(",") }, `已隐藏：${keys.length} 张。`);
  };

  const restorePicked = async () => {
    const keys = pickedKeys();
    if (!keys.length) {
      setStatus("请先勾选要恢复的壁纸。");
      return;
    }
    const merged = hiddenKeys().filter((key) => !keys.includes(key));
    await applyConfigPatch({ hiddenIds: merged.join(",") }, `已恢复：${keys.length} 张。`);
  };

  const deletePicked = async () => {
    const keys = pickedKeys().filter((key) => {
      const item = items.find((entry) => entry.key === key);
      return item && item.imported;
    });
    if (!keys.length) {
      setStatus("勾选项里没有插件导入的壁纸。");
      return;
    }
    root.dataset.delete = "start";
    try {
      for (const key of keys) {
        await window.hino.request("server.call", { method: "imports.remove", params: { key } });
      }
      root.dataset.delete = "ok";
      setStatus(`已删除 ${keys.length} 张导入壁纸。`);
      for (const key of keys) picked.delete(key);
      syncPicked();
      await load(true);
      // 删掉正在播放的壁纸后必须回退到可用项，不能把空工程留在选中状态。
      if (!items.some((item) => item.key === config.selected)) {
        const fallback = items.find((item) => item.supported && !hiddenKeys().includes(item.key));
        await applyConfigPatch(
          { selected: fallback ? fallback.key : "" },
          fallback ? `当前壁纸已删除，切换到 ${fallback.title}。` : "当前壁纸已删除，未找到可播放项。",
        );
      }
    } catch (error) {
      root.dataset.delete = "error";
      setStatus(`删除失败：${String((error && error.message) || error)}`);
    }
  };

  const rotateNow = async () => {
    const next = nextRotationKey();
    if (!next) {
      setStatus("轮播列表为空，先在壁纸库勾选并加入轮播。");
      root.dataset.rotationNext = "empty";
      return;
    }
    await applyConfigPatch({ selected: next }, "已切换到轮播下一张。");
    root.dataset.rotationNext = "ok";
  };

  const applyPreset = async (preset) => {
    const presetNote = document.getElementById("presetNote");
    try {
      // 先校验，再保存配置；配置保存失败时属性不写入，也不报“已应用”。
      const result = await window.hino.request("server.call", { method: "preset.apply", params: { document: preset } });
      const warnings = Array.isArray(result.warnings) ? result.warnings : [];
      root.dataset.presetWarnings = String(warnings.length);
      if (result.config && Object.keys(result.config).length) {
        const saved = await applyConfigPatch(result.config, "预设配置已保存。");
        if (!saved) throw new Error("预设配置保存失败，属性未写入");
      }
      await window.hino.request("server.call", { method: "preset.commit", params: { props: result.props || {} } });
      root.dataset.preset = "applied";
      presetNote.textContent = warnings.length ? `预设已应用，警告：${warnings.join("；")}` : "预设已应用。";
      await load(true);
      await openProperties();
    } catch (error) {
      root.dataset.preset = "error";
      presetNote.textContent = `预设应用失败：${String((error && error.message) || error)}`;
    }
  };

  const exportPreset = async () => {
    const presetNote = document.getElementById("presetNote");
    const text = document.getElementById("presetText");
    try {
      const result = await window.hino.request("server.call", { method: "preset.exportFile", params: {} });
      text.value = JSON.stringify(result.document, null, 2);
      document.getElementById("presetPath").textContent = `已写入 ${result.path}`;
      presetNote.textContent = "预设已导出。";
      root.dataset.preset = "exported";
      root.dataset.presetPath = result.path;
    } catch (error) {
      root.dataset.preset = "error";
      presetNote.textContent = `预设导出失败：${String((error && error.message) || error)}`;
    }
  };

  const load = async (force) => {
    refresh.disabled = true;
    setStatus("正在扫描壁纸库…");
    try {
      const data = await window.hino.request("server.call", {
        method: "wallpapers.list",
        params: force ? { force: true } : {},
      });
      items = Array.isArray(data.items) ? data.items : [];
      if (!origin) {
        const mediaInfo = await window.hino.request("server.call", {
          method: "media.origin",
          params: {},
        });
        origin = String(mediaInfo.origin || "");
        token = String(mediaInfo.token || "");
      }
      renderRoots(data);
      renderGrid();
      renderRotation();
      void openProperties();
      setStatus(force ? "已重新扫描。" : " ");
    } catch (error) {
      summary.textContent = "无法读取壁纸库";
      setStatus(`扫描失败：${String((error && error.message) || error)}`);
      root.dataset.list = "error";
    } finally {
      refresh.disabled = false;
    }
  };

  const saveConfig = async () => {
    const glassOn = document.getElementById("glass").checked;
    const panelAlpha = Number(document.getElementById("panelAlpha").value);
    const panelBlur = Number(document.getElementById("panelBlur").value);
    const values = {
      selected: String(config.selected || ""),
      fit: document.getElementById("fit").value,
      mute: document.getElementById("mute").checked,
      volume: Number(document.getElementById("volume").value),
      paused: document.getElementById("paused").checked,
      playbackRate: String(document.getElementById("playbackRate").value),
      sceneFps: String(document.getElementById("sceneFps").value),
      pictureSlideSeconds: Number(document.getElementById("pictureSlideSeconds").value),
      flip: document.getElementById("flip").checked,
      switchTransition: document.getElementById("switchTransition").value,
      dim: Number(document.getElementById("dim").value),
      glass: glassOn,
      glassAlpha: panelAlpha,
      glassBlur: panelBlur,
      panelAlpha: glassOn ? panelAlpha : 100,
      panelBlur: glassOn ? panelBlur : 0,
      extraRoots: document.getElementById("extraRoots").value.trim(),
      hiddenIds: String(config.hiddenIds || ""),
      rotationEnabled: document.getElementById("rotationEnabled").checked,
      rotationIds: String(config.rotationIds || ""),
      rotationInterval: String(document.getElementById("rotationInterval").value),
      rotationOrder: document.getElementById("rotationOrder").value,
      mediaAudio: document.getElementById("mediaAudio").checked,
      mediaNowPlaying: document.getElementById("mediaNowPlaying").checked,
      mediaLyricsOnline: document.getElementById("mediaLyricsOnline").checked,
    };
    const rootsChanged = values.extraRoots !== document.getElementById("extraRoots").defaultValue;
    save.disabled = true;
    setStatus("正在保存…");
    try {
      const saved = await window.hino.request("config.save", { values });
      config = saved && typeof saved === "object" ? saved : values;
      dirty = false;
      document.getElementById("extraRoots").defaultValue = values.extraRoots;
      root.dataset.saved = "1";
      setStatus("已保存。");
      renderGrid();
      renderRotation();
      if (rootsChanged) await load(false);
    } catch (error) {
      root.dataset.saved = "0";
      setStatus(`保存失败：${String((error && error.message) || error)}`);
    } finally {
      save.disabled = false;
    }
  };

  for (const input of document.querySelectorAll(".options input, .options select, #rotationInterval, #rotationOrder, #mediaAudio, #mediaNowPlaying, #mediaLyricsOnline")) {
    input.addEventListener("input", () => {
      syncOutputs();
      dirty = true;
      setStatus("有未保存的修改。");
      root.dataset.saved = "0";
    });
  }
  document.getElementById("rotationEnabled").addEventListener("change", (event) => {
    void applyConfigPatch({ rotationEnabled: event.currentTarget.checked }, event.currentTarget.checked ? "已启用轮播。" : "已停用轮播。");
  });
  document.getElementById("glass").addEventListener("change", (event) => {
    syncGlass();
    syncOutputs();
    dirty = true;
    setStatus("有未保存的修改。");
    root.dataset.saved = "0";
  });
  search.addEventListener("input", renderGrid);
  unsupported.addEventListener("change", renderGrid);
  showHidden.addEventListener("change", renderGrid);
  typeFilter.addEventListener("change", renderGrid);
  refresh.addEventListener("click", () => void load(true));
  save.addEventListener("click", () => void saveConfig());
  document.getElementById("sceneRetry").addEventListener("click", () => void retryScene());
  document.getElementById("customFrame").addEventListener("change", (event) => {
    const input = event.currentTarget;
    const file = input.files && input.files[0];
    if (file) void importCustomFrame(file);
    input.value = "";
  });
  document.getElementById("playSelected").addEventListener("click", () => void playSelected());
  document.getElementById("addRotation").addEventListener("click", () => void addToRotation());
  document.getElementById("removeRotation").addEventListener("click", () => void removeFromRotation());
  document.getElementById("hideSelected").addEventListener("click", () => void hidePicked());
  document.getElementById("restoreSelected").addEventListener("click", () => void restorePicked());
  document.getElementById("deleteImported").addEventListener("click", () => void deletePicked());
  document.getElementById("rotationNext").addEventListener("click", () => void rotateNow());
  document.getElementById("propsResetAll").addEventListener("click", () => void resetAllProps());
  document.getElementById("importImage").addEventListener("change", (event) => {
    const input = event.currentTarget;
    const file = input.files && input.files[0];
    if (file) void importMedia(file, "image");
    input.value = "";
  });
  document.getElementById("importVideo").addEventListener("change", (event) => {
    const input = event.currentTarget;
    const file = input.files && input.files[0];
    if (file) void importMedia(file, "video");
    input.value = "";
  });
  document.getElementById("presetExportFile").addEventListener("click", () => void exportPreset());
  document.getElementById("presetApplyText").addEventListener("click", () => {
    const text = document.getElementById("presetText").value.trim();
    if (!text) {
      document.getElementById("presetNote").textContent = "请先粘贴预设 JSON。";
      return;
    }
    try {
      void applyPreset(JSON.parse(text));
    } catch (error) {
      root.dataset.preset = "error";
      document.getElementById("presetNote").textContent = `预设 JSON 无法解析：${String((error && error.message) || error)}`;
    }
  });
  document.getElementById("presetFile").addEventListener("change", async (event) => {
    const input = event.currentTarget;
    const file = input.files && input.files[0];
    if (file) {
      const text = await file.text();
      try {
        void applyPreset(JSON.parse(text));
      } catch (error) {
        root.dataset.preset = "error";
        document.getElementById("presetNote").textContent = `预设 JSON 无法解析：${String((error && error.message) || error)}`;
      }
    }
    input.value = "";
  });
  startScenePolling();

  const refreshMediaState = async () => {
    try {
      const status = await window.hino.request("server.call", { method: "media.status", params: {} });
      root.dataset.mediaBridge = status.ok ? "ok" : "error";
      root.dataset.mediaBridgeReason = String(status.reason || "");
      if (!status.enabled) {
        document.getElementById("mediaState").textContent = "系统媒体已在设置中关闭。";
        return;
      }
      if (!status.ok) {
        document.getElementById("mediaState").textContent = `媒体桥不可用：${status.reason || "未知原因"}`;
        return;
      }
      const now = await window.hino.request("server.call", { method: "media.nowPlaying", params: {} });
      const version = status.bridge ? String(status.bridge.version || "?") : "?";
      if (now.hasMedia) {
        const stateText = now.state === 1 ? "播放中" : now.state === 2 ? "已暂停" : "已停止";
        document.getElementById("mediaState").textContent =
          `媒体桥 ${version}：${now.title || "(无标题)"} — ${now.artist || "(未知艺术家)"} · ${stateText} · 封面 ${now.hasThumbnail ? "有" : "无"}`;
        root.dataset.mediaNow = stateText;
      } else {
        document.getElementById("mediaState").textContent = `媒体桥 ${version}：当前无媒体会话。`;
        root.dataset.mediaNow = "none";
      }
    } catch (error) {
      root.dataset.mediaBridge = "error";
      root.dataset.mediaBridgeReason = String((error && error.message) || error);
      document.getElementById("mediaState").textContent = "媒体状态读取失败。";
    }
  };
  void refreshMediaState();
  window.setInterval(() => void refreshMediaState(), 3000);

  window.hino.on((message) => {
    if (message.type === "init") {
      config = message.payload.config || {};
      root.dataset.init = "1";
      applyInputs();
      document.getElementById("extraRoots").defaultValue = String(config.extraRoots || "");
      void load(false);
      return;
    }
    if (message.type === "config" && !dirty) {
      config = message.payload || {};
      applyInputs();
      document.getElementById("extraRoots").defaultValue = String(config.extraRoots || "");
      renderGrid();
      renderRotation();
      void openProperties();
    }
  });

  window.hino.ready();
})();
