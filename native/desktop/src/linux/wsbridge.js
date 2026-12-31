// Runs in the top frame of deployment pages, before the page scripts.
// WebKitGTK sends no client certificate on a WebSocket, so WebSockets to the
// deployment go through the app, which opens them with the certificate.
(() => {
  const handler = window.webkit?.messageHandlers?.odWebSocket;
  if (!handler) return;
  const DOMAIN = "__DOMAIN__";
  const ours = (url) => {
    try {
      const { protocol, hostname } = new URL(url, location.href);
      return (
        protocol === "wss:" &&
        (hostname === DOMAIN || hostname.endsWith("." + DOMAIN))
      );
    } catch {
      return false;
    }
  };
  // CryptPad opens its WebSocket in a worker unless told otherwise, and page
  // scripts like this one do not run in workers.
  if (location.hostname === "cryptpad." + DOMAIN) {
    try {
      localStorage.setItem("CryptPad_noWorkers", "1");
    } catch {}
  }

  // Popups share the handler with their opener. The key tells the app which
  // window a request comes from, and which events are for this page.
  const PAGE = crypto.randomUUID();
  Object.defineProperty(window, "__odPage", { value: PAGE });

  const Native = window.WebSocket;
  const sockets = new Map();
  let nextId = 1;
  const post = (message) =>
    handler.postMessage(JSON.stringify({ ...message, page: PAGE }));
  const encode = (bytes) => {
    let text = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    return btoa(text);
  };
  const decode = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

  class BridgedWebSocket extends EventTarget {
    constructor(url, protocols) {
      if (!ours(url)) return new Native(url, protocols);
      super();
      this.url = new URL(url, location.href).href;
      this.readyState = 0;
      this.protocol = "";
      this.extensions = "";
      this.bufferedAmount = 0;
      this.binaryType = "blob";
      this.onopen = this.onmessage = this.onerror = this.onclose = null;
      this._id = nextId++;
      // Binary sends from a Blob resolve later; keep the order of the frames.
      this._queue = Promise.resolve();
      sockets.set(this._id, this);
      post({
        op: "open",
        id: this._id,
        url: this.url,
        protocols: protocols == null ? [] : [].concat(protocols),
      });
    }

    send(data) {
      if (this.readyState === 0)
        throw new DOMException(
          "Still in CONNECTING state.",
          "InvalidStateError",
        );
      if (this.readyState !== 1) return;
      const id = this._id;
      this._queue = this._queue.then(async () => {
        if (typeof data === "string")
          return post({ op: "send", id, text: data });
        const buffer =
          data instanceof Blob
            ? await data.arrayBuffer()
            : ArrayBuffer.isView(data)
              ? data.buffer.slice(
                  data.byteOffset,
                  data.byteOffset + data.byteLength,
                )
              : data;
        post({ op: "send", id, binary: encode(new Uint8Array(buffer)) });
      });
    }

    close(code, reason) {
      if (this.readyState >= 2) return;
      this.readyState = 2;
      const id = this._id;
      this._queue = this._queue.then(() =>
        post({ op: "close", id, code: code ?? 1000, reason: reason ?? "" }),
      );
    }
  }
  ["CONNECTING", "OPEN", "CLOSING", "CLOSED"].forEach((name, value) => {
    BridgedWebSocket[name] = value;
    BridgedWebSocket.prototype[name] = value;
  });

  // The app calls this with the events of a socket.
  window.__odWebSocket = (page, id, event) => {
    if (page !== PAGE) return;
    const socket = sockets.get(id);
    if (!socket) return;
    const fire = (e) => {
      socket.dispatchEvent(e);
      const listener = socket["on" + e.type];
      if (typeof listener === "function") listener.call(socket, e);
    };
    switch (event.type) {
      case "open":
        socket.readyState = 1;
        socket.protocol = event.protocol || "";
        fire(new Event("open"));
        break;
      case "message": {
        let data = event.text;
        if (data === undefined) {
          const bytes = decode(event.binary);
          data =
            socket.binaryType === "arraybuffer"
              ? bytes.buffer
              : new Blob([bytes]);
        }
        fire(
          new MessageEvent("message", {
            data,
            origin: new URL(socket.url).origin,
          }),
        );
        break;
      }
      case "error":
        fire(new Event("error"));
        break;
      case "close":
        socket.readyState = 3;
        sockets.delete(id);
        fire(
          new CloseEvent("close", {
            code: event.code,
            reason: event.reason || "",
            wasClean: !!event.clean,
          }),
        );
        break;
    }
  };
  window.WebSocket = BridgedWebSocket;
})();
