(() => {
  let sequence = 0;
  let port;
  let initialized = false;
  const pending = new Map();
  const listeners = new Set();

  const receive = (data) => {
    if (data?.__hino !== 1) return;
    if (data.type === "init" || data.type === "theme") {
      document.documentElement.dataset.theme =
        data.type === "init" ? data.payload.theme ?? "light" : data.payload;
    }
    if (["init", "config", "theme"].includes(data.type)) {
      for (const listener of listeners) listener(data);
    } else if (data.type === "response") {
      const entry = pending.get(data.id);
      if (!entry) return;
      pending.delete(data.id);
      clearTimeout(entry.timer);
      if (data.ok) entry.resolve(data.result);
      else entry.reject(new Error(String(data.error)));
    }
  };

  window.addEventListener("message", (event) => {
    if (event.source !== parent || event.data?.__hino !== 1) return;
    if (event.data.type === "init") {
      if (initialized) return;
      initialized = true;
      [port] = event.ports;
      if (port) port.onmessage = ({ data }) => receive(data);
    } else if (port || !initialized) {
      return;
    }
    receive(event.data);
  });

  window.hino = {
    request(method, params = {}) {
      if (!initialized) return Promise.reject(new Error("宿主尚未就绪。"));
      if (pending.size >= 16) return Promise.reject(new Error("请求过多。"));
      const id = String(++sequence);
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error("宿主请求超时。"));
        }, 35000);
        pending.set(id, { resolve, reject, timer });
        const message = { __hino: 1, type: "request", id, method, params };
        if (port) port.postMessage(message);
        else parent.postMessage(message, "*");
      });
    },
    on(listener) {
      listeners.add(listener);
    },
    ready() {
      parent.postMessage({ __hino: 1, type: "ready", transport: "port" }, "*");
    },
  };
})();
