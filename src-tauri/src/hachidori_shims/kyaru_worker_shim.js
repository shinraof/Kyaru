/*
 * Kyaru worker fetch shim prepended dynamically to Hachidori worker entrypoints.
 * Routes external HTTPS dictionary downloads through Kyaru's SSRF-hardened proxy
 * (preserving Response.url via X-Kyaru-Final-Url) and loopback AnkiConnect calls
 * through Kyaru's Anki relay.
 */
(function () {
  "use strict";

  const BASE_URL = String(__KYARU_BASE_URL__ || "").replace(/\/+$/, "");
  const SESSION_TOKEN = String(__KYARU_SESSION_TOKEN__ || "");
  const ANKI_ENDPOINT = String(__KYARU_ANKI_ENDPOINT__ || "http://127.0.0.1:8765").replace(/\/+$/, "");

  const effectiveBaseUrl = BASE_URL || self.location.origin;
  const baseOrigin = (() => {
    try {
      return new URL(effectiveBaseUrl, self.location.href).origin;
    } catch {
      return self.location.origin;
    }
  })();

  const origFetch = globalThis.fetch.bind(globalThis);

  function wrapResponseWithUrl(resp, finalUrl) {
    return new Proxy(resp, {
      get(target, prop) {
        if (prop === "url") return finalUrl;
        const val = Reflect.get(target, prop, target);
        return typeof val === "function" ? val.bind(target) : val;
      },
    });
  }

  function isAnkiConnectUrl(urlStr) {
    try {
      const u = new URL(urlStr, self.location.href);
      if (u.protocol !== "http:") return false;
      const host = u.hostname.toLowerCase();
      const target = new URL(ANKI_ENDPOINT);
      if (host === target.hostname.toLowerCase() && u.port === target.port) {
        return true;
      }
      return (host === "127.0.0.1" || host === "localhost") && u.port === "8765";
    } catch {
      return false;
    }
  }

  globalThis.fetch = async function kyaruWorkerPatchedFetch(input, init) {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input?.url || "";
    if (!rawUrl || rawUrl.startsWith("blob:") || rawUrl.startsWith("data:")) {
      return origFetch(input, init);
    }

    let parsed;
    try {
      parsed = new URL(rawUrl, self.location.href);
    } catch {
      return origFetch(input, init);
    }

    if (parsed.origin === baseOrigin || parsed.origin === self.location.origin) {
      return origFetch(input, init);
    }

    if (isAnkiConnectUrl(parsed.href)) {
      const headers = new Headers(init?.headers || (input instanceof Request ? input.headers : undefined));
      headers.set("Content-Type", "application/json");
      headers.set("X-Kyaru-Hachidori-Token", SESSION_TOKEN);
      headers.set("X-Kyaru-API", "1");
      const body = init?.body ?? (input instanceof Request ? await input.clone().text() : undefined);
      return origFetch(`${effectiveBaseUrl}/__kyaru_anki_proxy`, {
        method: init?.method || (input instanceof Request ? input.method : "POST"),
        headers,
        body,
        signal: init?.signal,
      });
    }

    if (parsed.protocol === "https:") {
      const headers = new Headers();
      headers.set("X-Kyaru-Hachidori-Token", SESSION_TOKEN);
      headers.set("X-Kyaru-API", "1");
      const resp = await origFetch(
        `${effectiveBaseUrl}/__kyaru_remote_proxy?url=${encodeURIComponent(parsed.href)}`,
        {
          method: "GET",
          headers,
          signal: init?.signal,
        },
      );
      const finalUrl = resp.headers.get("X-Kyaru-Final-Url") || parsed.href;
      return wrapResponseWithUrl(resp, finalUrl);
    }

    return origFetch(input, init);
  };
})();
