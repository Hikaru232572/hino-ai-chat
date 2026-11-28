(() => {
  const root = document.documentElement;
  const alpha = document.getElementById("alpha");
  const labelInput = document.getElementById("labelText");
  const save = document.getElementById("save");
  const status = document.getElementById("status");
  const mark = document.getElementById("mark");

  root.dataset.script = "1";

  const recordImage = () => {
    root.dataset.image = mark.naturalWidth > 0 ? "1" : "0";
  };
  mark.addEventListener("load", recordImage);
  if (mark.complete) recordImage();

  try {
    root.dataset.parentDom = window.parent.document ? "readable" : "null";
  } catch (error) {
    root.dataset.parentDom = `blocked:${error.name}`;
  }
  root.dataset.internals = typeof window.__TAURI_INTERNALS__;
  if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {
    window.__TAURI_INTERNALS__.invoke("bootstrap", {}).then(
      () => {
        root.dataset.ipc = "allowed";
      },
      (error) => {
        root.dataset.ipc = `denied:${String(
          (error && error.message) || error,
        )}`;
      },
    );
  } else {
    root.dataset.ipc = "missing";
  }

  function paint(config) {
    alpha.value = String(config.panelAlpha ?? 78);
    labelInput.value = String(config.label || "");
    status.textContent = "已加载";
    root.dataset.init = "1";
  }

  window.hino.on((message) => {
    if (message.type === "init") {
      root.dataset.mode = String(message.payload.mode || "");
      paint(message.payload.config || {});
    } else if (message.type === "config" && root.dataset.saved !== "1") {
      paint(message.payload || {});
    }
  });

  save.addEventListener("click", async () => {
    status.textContent = "保存中";
    try {
      const saved = await window.hino.request("config.save", {
        values: {
          panelAlpha: Number(alpha.value),
          label: labelInput.value,
        },
      });
      paint(saved);
      status.textContent = "已保存";
      root.dataset.saved = "1";
    } catch (error) {
      status.textContent = `保存失败：${String(
        (error && error.message) || error,
      )}`;
      root.dataset.saved = "0";
    }
  });

  document.fonts.ready.then(() => {
    root.dataset.font = document.fonts.check('16px "HinoTest"') ? "1" : "0";
  });

  window.hino.ready();
})();
