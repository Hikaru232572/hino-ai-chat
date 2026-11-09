(() => {
  let sequence = 0;
  const pending = new Map();
  const listeners = [];

  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.__hino !== 1) return;
    if (data.type === "init" || data.type === "config") {
      for (const listener of listeners) listener(data);
      return;
    }
    if (data.type === "response") {
      const entry = pending.get(data.id);
      if (!entry) return;
      pending.delete(data.id);
      if (data.ok) entry.resolve(data.result);
      else entry.reject(new Error(String(data.error)));
    }
  });

  window.hino = {
    request(method, params) {
      const id = String((sequence += 1));
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        parent.postMessage(
          { __hino: 1, type: "request", id, method, params },
          "*",
        );
      });
    },
    on(listener) {
      listeners.push(listener);
    },
    ready() {
      parent.postMessage({ __hino: 1, type: "ready" }, "*");
    },
  };
})();
