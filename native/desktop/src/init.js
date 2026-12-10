// Runs in every frame before the page scripts. Only the bundle gets the bridge.
(() => {
  const app =
    location.protocol === "tauri:" ||
    location.hostname === "tauri.localhost" ||
    location.hostname === "localhost";
  if (!app || window.top !== window) return;

  // Capacitor reads this name: isNativePlatform() is true, and the plugins load
  // their "desktop" implementations.
  window.CapacitorCustomPlatform = { name: "desktop", plugins: {} };

  // The deployment API sends no CORS headers. Send cross-origin HTTPS requests
  // through the app, as CapacitorHttp does on Android and iOS.
  const pageFetch = window.fetch.bind(window);
  const encode = (buffer) => {
    const bytes = new Uint8Array(buffer);
    let text = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    }
    return btoa(text);
  };
  const decode = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

  window.fetch = async (input, init) => {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (url.protocol !== "https:" || url.origin === location.origin) {
      return pageFetch(input, init);
    }
    const body =
      request.method === "GET" || request.method === "HEAD"
        ? null
        : await request.arrayBuffer();
    const reply = await window.__TAURI_INTERNALS__
      .invoke("http_request", {
        url: request.url,
        method: request.method,
        headers: [...request.headers],
        body: body && body.byteLength ? encode(body) : null,
      })
      .catch((error) => {
        throw new TypeError(error?.message ?? "Failed to fetch");
      });
    const empty = [101, 204, 205, 304].includes(reply.status);
    return new Response(empty ? null : decode(reply.body), {
      status: reply.status,
      headers: reply.headers,
    });
  };
})();
