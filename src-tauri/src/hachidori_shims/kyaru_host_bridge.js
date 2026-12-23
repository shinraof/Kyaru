/*
 * Kyaru parent-window RPC bridge running inside /__kyaru_host.html.
 * Uses a distinct non-background owner ID and settings.html sender URL so
 * messages always route through background.js to offscreen.html.
 */
const BRIDGE_OWNER = `kyaru-host-bridge-${
  typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
    ? crypto.randomUUID()
    : Math.random().toString(36).slice(2)
}`;

const ENGINE_TARGET = "hoshidicts-offscreen";
const WORKER_TARGET = "hoshidicts-worker";
const SETUP_TARGET = "hachidori-setup";

function sendAsSettings(message) {
  const send = window.__KYARU_SEND_AS_CONTEXT__;
  if (typeof send !== "function") {
    return Promise.reject(new Error("Kyaru Hachidori bus is not initialized"));
  }
  const url = globalThis.chrome?.runtime?.getURL?.("settings.html") || `${location.origin}/settings.html`;
  return send(BRIDGE_OWNER, url, message);
}

function makeReqId(prefix) {
  return `kyaru-${prefix}-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

async function handleRpc(method, params = {}) {
  switch (method) {
    case "ping": {
      return {
        ok: true,
        version: globalThis.chrome?.runtime?.getManifest?.()?.version || null,
      };
    }

    case "status": {
      const [engineRes, stateRes] = await Promise.all([
        sendAsSettings({
          target: ENGINE_TARGET,
          type: "hd_status",
          requestId: makeReqId("status"),
        }).catch((err) => ({ ok: false, error: String(err?.message || err) })),
        sendAsSettings({
          target: WORKER_TARGET,
          type: "hd_state_read",
          requestId: makeReqId("state"),
        }).catch(() => null),
      ]);

      const dicts = Array.isArray(stateRes?.state?.dictionaries)
        ? stateRes.state.dictionaries.map((d) => ({
            id: String(d.id ?? ""),
            title: String(d.displayName || d.title || ""),
            revision: d.revision ?? null,
            enabled: d.enabled !== false,
            termCount: Number(d.termCount) || 0,
          }))
        : [];

      return {
        ready: engineRes?.ready === true,
        loading: engineRes?.loading === true,
        dictionaryCount: Number(engineRes?.dictionaryCount ?? dicts.length) || 0,
        storageBackend: engineRes?.storageBackend ?? null,
        threaded: typeof engineRes?.threaded === "boolean" ? engineRes.threaded : null,
        version: globalThis.chrome?.runtime?.getManifest?.()?.version || null,
        dictionaries: dicts,
        error: engineRes?.error ?? null,
      };
    }

    case "lookup": {
      const text = String(params.text ?? "");
      const scanLength = Number(params.scanLength) || 16;
      const maxResults = Number(params.maxResults) || 12;
      const res = await sendAsSettings({
        target: ENGINE_TARGET,
        type: "hd_lookup",
        requestId: makeReqId("lookup"),
        text,
        maxResults,
        scanLength,
        options: {
          frequencyDictionary: "",
          frequencyOrder: "auto",
          primaryReading: "",
        },
      });
      if (res && res.ok === false) {
        throw new Error(res.error || "Embedded Hachidori lookup failed");
      }
      return res;
    }

    case "installRecommended": {
      const sourceIds = Array.isArray(params.sourceIds) ? params.sourceIds : [];
      return sendAsSettings({
        target: SETUP_TARGET,
        type: "hd_setup_install",
        requestId: makeReqId("setup"),
        sourceIds,
        recordSetup: false,
      });
    }

    case "importArchive": {
      const fileName = String(params.fileName || "dictionary.zip");
      const raw = params.bytes;
      const blobBytes = raw instanceof ArrayBuffer ? raw : raw?.buffer ?? raw;
      if (!blobBytes) {
        throw new Error("Missing dictionary archive bytes");
      }
      const blob = new Blob([blobBytes], { type: "application/zip" });
      const blobUrl = URL.createObjectURL(blob);
      try {
        const res = await sendAsSettings({
          target: ENGINE_TARGET,
          type: "hd_import",
          requestId: makeReqId("import"),
          blobUrl,
          fileName,
        });
        if (res && res.ok === false) {
          throw new Error(res.error || "Dictionary import failed");
        }
        return res;
      } finally {
        URL.revokeObjectURL(blobUrl);
      }
    }

    default:
      throw new Error(`Unknown Hachidori RPC method: ${method}`);
  }
}

window.addEventListener("message", (event) => {
  if (event.source !== window.parent) return;
  const data = event.data;
  if (!data || data.channel !== "kyaru-hachidori-rpc" || data.kind !== "req") return;

  const { id, method, params } = data;
  const targetOrigin =
    event.origin && event.origin !== "null" ? event.origin : "*";
  Promise.resolve()
    .then(() => handleRpc(method, params))
    .then(
      (result) => {
        window.parent.postMessage(
          { channel: "kyaru-hachidori-rpc", kind: "res", id, ok: true, result },
          targetOrigin,
        );
      },
      (err) => {
        window.parent.postMessage(
          {
            channel: "kyaru-hachidori-rpc",
            kind: "res",
            id,
            ok: false,
            error: String(err?.message || err),
          },
          targetOrigin,
        );
      },
    );
});

function announceReady() {
  const version = globalThis.chrome?.runtime?.getManifest?.()?.version || null;
  window.parent?.postMessage(
    { channel: "kyaru-hachidori-rpc", kind: "ready", version },
    "*",
  );
}

if (document.readyState === "complete") {
  announceReady();
} else {
  window.addEventListener("load", announceReady, { once: true });
}
