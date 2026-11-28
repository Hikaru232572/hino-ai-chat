(() => {
  const root = document.documentElement;
  const video = document.getElementById("video");
  const label = document.getElementById("label");
  const mark = document.getElementById("mark");
  let loadedPath = "";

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

  async function loadMedia(path) {
    if (!path || path === loadedPath) return;
    loadedPath = path;
    try {
      const url = await window.hino.request("media.url", { path });
      root.dataset.mediaHost = url.startsWith("http://127.0.0.1:")
        ? "loopback"
        : "other";
      video.src = url;
      video.addEventListener("loadedmetadata", () => {
        root.dataset.video = "metadata";
        root.dataset.duration = video.duration.toFixed(3);
        video.play().catch((error) => {
          root.dataset.play = String(error.name);
        });
        video.currentTime = Math.min(2, video.duration / 2);
      });
      video.addEventListener("seeked", () => {
        root.dataset.seek = "ok";
        root.dataset.currentTime = video.currentTime.toFixed(2);
      });
      video.addEventListener("error", () => {
        root.dataset.video = "error";
      });
    } catch (error) {
      root.dataset.video = `request-error:${String(
        (error && error.message) || error,
      )}`;
    }
  }

  function apply(config) {
    label.textContent = String(config.label || "");
    void loadMedia(String(config.mediaPath || ""));
  }

  window.hino.on((message) => {
    if (message.type === "init") {
      root.dataset.mode = String(message.payload.mode || "");
      root.dataset.init = "1";
      apply(message.payload.config || {});
    } else if (message.type === "config") {
      apply(message.payload || {});
    }
  });

  document.fonts.ready.then(() => {
    root.dataset.font = document.fonts.check('16px "HinoTest"') ? "1" : "0";
  });

  window.hino.ready();
})();
