/*
 * Kyaru WebExtension chrome.* polyfill for hosting unmodified Hachidori v0.6.x.
 *
 * Intentionally leaves chrome.offscreen, chrome.runtime.getContexts, and
 * chrome.alarms undefined so Hachidori runs in its built-in Firefox
 * background-page (<iframe src="offscreen.html">) and timer-alarm modes.
 */
(function () {
  "use strict";

  const EXT_ID = "kyaru-embedded-hachidori";
  const BASE_URL = String(__KYARU_BASE_URL__ || "").replace(/\/+$/, "");
  const SESSION_TOKEN = String(__KYARU_SESSION_TOKEN__ || "");
  const MANIFEST = __KYARU_MANIFEST_JSON__;
  const ANKI_ENDPOINT = String(__KYARU_ANKI_ENDPOINT__ || "http://127.0.0.1:8765").replace(/\/+$/, "");

  const effectiveBaseUrl = BASE_URL || location.origin;
  const baseOrigin = (() => {
    try {
      return new URL(effectiveBaseUrl, location.href).origin;
    } catch {
      return location.origin;
    }
  })();

  const contextId =
    typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID()
      : `ctx-${Math.random().toString(36).slice(2)}-${Date.now()}`;

  const currentScript = document.currentScript;
  const isHub = Boolean(currentScript && currentScript.dataset && currentScript.dataset.role === "background");

  function makeEvent() {
    const listeners = [];
    return {
      addListener(fn) {
        if (typeof fn === "function" && !listeners.includes(fn)) {
          listeners.push(fn);
        }
      },
      removeListener(fn) {
        const idx = listeners.indexOf(fn);
        if (idx >= 0) listeners.splice(idx, 1);
      },
      hasListener(fn) {
        return listeners.includes(fn);
      },
      fire(...args) {
        for (const fn of [...listeners]) {
          try {
            fn(...args);
          } catch (err) {
            console.error("[kyaru-hachidori-shim] listener error:", err);
          }
        }
      },
    };
  }

  function cloneValue(val) {
    if (val === undefined) return undefined;
    if (typeof structuredClone === "function") {
      try {
        return structuredClone(val);
      } catch {
        // Fallback below for non-cloneable edge cases
      }
    }
    try {
      return JSON.parse(JSON.stringify(val));
    } catch {
      return val;
    }
  }

  function resolveUrl(path) {
    const clean = String(path ?? "").replace(/^\/+/, "");
    return `${effectiveBaseUrl}/${clean}`;
  }

  function senderInfo(customUrl) {
    return {
      id: EXT_ID,
      url: customUrl || location.href.split("#")[0],
    };
  }

  // =========================================================================
  // BroadcastChannel for cross-iframe storage sync, RPC, and ports
  // =========================================================================
  const bcName = `kyaru-hachidori-bus:${effectiveBaseUrl}`;
  const bc = typeof BroadcastChannel === "function" ? new BroadcastChannel(bcName) : null;

  // =========================================================================
  // IndexedDB-backed chrome.storage.local + in-memory chrome.storage.session
  // =========================================================================
  const STORAGE_DB_NAME = "kyaru_hachidori_chrome_storage";
  const STORAGE_STORE_NAME = "kv";
  const localCache = new Map();
  const sessionCache = new Map();
  const storageChanged = makeEvent();
  let storageDbPromise = null;
  let storageHydrated = false;
  let storageWriteChain = Promise.resolve();

  function openStorageDb() {
    if (storageDbPromise) return storageDbPromise;
    storageDbPromise = new Promise((resolve, reject) => {
      if (typeof indexedDB === "undefined") {
        storageHydrated = true;
        resolve(null);
        return;
      }
      const req = indexedDB.open(STORAGE_DB_NAME, 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORAGE_STORE_NAME)) {
          db.createObjectStore(STORAGE_STORE_NAME);
        }
      };
      req.onsuccess = () => {
        const db = req.result;
        const tx = db.transaction(STORAGE_STORE_NAME, "readonly");
        const store = tx.objectStore(STORAGE_STORE_NAME);
        const cursorReq = store.openCursor();
        cursorReq.onsuccess = () => {
          const cursor = cursorReq.result;
          if (cursor) {
            localCache.set(String(cursor.key), cloneValue(cursor.value));
            cursor.continue();
          }
        };
        tx.oncomplete = () => {
          storageHydrated = true;
          resolve(db);
        };
        tx.onerror = () => {
          storageHydrated = true;
          resolve(db);
        };
      };
      req.onerror = () => {
        storageHydrated = true;
        reject(req.error || new Error("IndexedDB open failed"));
      };
    }).catch((err) => {
      console.warn("[kyaru-hachidori-shim] storage fallback to memory:", err);
      storageHydrated = true;
      return null;
    });
    return storageDbPromise;
  }

  function ensureStorageReady() {
    if (storageHydrated) return Promise.resolve(null);
    return openStorageDb();
  }

  function readFromMap(map, query) {
    const out = {};
    if (query === null || query === undefined) {
      for (const [k, v] of map.entries()) out[k] = cloneValue(v);
      return out;
    }
    if (typeof query === "string") {
      if (map.has(query)) out[query] = cloneValue(map.get(query));
      return out;
    }
    if (Array.isArray(query)) {
      for (const k of query) {
        if (map.has(k)) out[k] = cloneValue(map.get(k));
      }
      return out;
    }
    if (typeof query === "object") {
      for (const [k, fallback] of Object.entries(query)) {
        out[k] = map.has(k) ? cloneValue(map.get(k)) : cloneValue(fallback);
      }
      return out;
    }
    return out;
  }

  function settleStorageResult(promise, callback) {
    if (typeof callback === "function") {
      promise.then(
        (res) => callback(res),
        (err) => {
          chrome.runtime.lastError = { message: String(err?.message || err) };
          try {
            callback(undefined);
          } finally {
            chrome.runtime.lastError = undefined;
          }
        },
      );
      return undefined;
    }
    return promise;
  }

  function emitStorageChanges(changes, area, broadcast) {
    if (!changes || Object.keys(changes).length === 0) return;
    storageChanged.fire(cloneValue(changes), area);
    if (broadcast && bc) {
      bc.postMessage({
        kind: "storage_changed",
        from: contextId,
        area,
        changes: cloneValue(changes),
      });
    }
  }

  function createLocalStorageArea() {
    return {
      get(query, callback) {
        const p = ensureStorageReady().then(() => readFromMap(localCache, query));
        return settleStorageResult(p, callback);
      },
      set(items, callback) {
        const p = (storageWriteChain = storageWriteChain
          .then(() => ensureStorageReady())
          .then(async (db) => {
            const changes = {};
            const entries = Object.entries(items || {});
            for (const [k, v] of entries) {
              const nextVal = cloneValue(v);
              const hadOld = localCache.has(k);
              const oldVal = hadOld ? cloneValue(localCache.get(k)) : undefined;
              localCache.set(k, nextVal);
              changes[k] = hadOld ? { oldValue: oldVal, newValue: cloneValue(nextVal) } : { newValue: cloneValue(nextVal) };
            }
            if (db && entries.length > 0) {
              await new Promise((resolve, reject) => {
                const tx = db.transaction(STORAGE_STORE_NAME, "readwrite");
                const store = tx.objectStore(STORAGE_STORE_NAME);
                for (const [k] of entries) {
                  store.put(localCache.get(k), k);
                }
                tx.oncomplete = () => resolve();
                tx.onerror = () => reject(tx.error || new Error("IndexedDB write failed"));
              });
            }
            emitStorageChanges(changes, "local", true);
          }));
        return settleStorageResult(p, callback);
      },
      remove(keys, callback) {
        const keyList = Array.isArray(keys) ? keys : [keys];
        const p = (storageWriteChain = storageWriteChain
          .then(() => ensureStorageReady())
          .then(async (db) => {
            const changes = {};
            for (const k of keyList) {
              if (localCache.has(k)) {
                changes[k] = { oldValue: cloneValue(localCache.get(k)) };
                localCache.delete(k);
              }
            }
            if (db && keyList.length > 0) {
              await new Promise((resolve, reject) => {
                const tx = db.transaction(STORAGE_STORE_NAME, "readwrite");
                const store = tx.objectStore(STORAGE_STORE_NAME);
                for (const k of keyList) {
                  store.delete(k);
                }
                tx.oncomplete = () => resolve();
                tx.onerror = () => reject(tx.error || new Error("IndexedDB delete failed"));
              });
            }
            emitStorageChanges(changes, "local", true);
          }));
        return settleStorageResult(p, callback);
      },
      clear(callback) {
        const p = (storageWriteChain = storageWriteChain
          .then(() => ensureStorageReady())
          .then(async (db) => {
            const changes = {};
            for (const [k, v] of localCache.entries()) {
              changes[k] = { oldValue: cloneValue(v) };
            }
            localCache.clear();
            if (db) {
              await new Promise((resolve, reject) => {
                const tx = db.transaction(STORAGE_STORE_NAME, "readwrite");
                const store = tx.objectStore(STORAGE_STORE_NAME);
                store.clear();
                tx.oncomplete = () => resolve();
                tx.onerror = () => reject(tx.error || new Error("IndexedDB clear failed"));
              });
            }
            emitStorageChanges(changes, "local", true);
          }));
        return settleStorageResult(p, callback);
      },
      getBytesInUse(keys, callback) {
        const actualCb = typeof keys === "function" ? keys : callback;
        const query = typeof keys === "function" ? null : keys;
        const p = ensureStorageReady().then(() => {
          const snap = readFromMap(localCache, query);
          try {
            return new TextEncoder().encode(JSON.stringify(snap)).byteLength;
          } catch {
            return 0;
          }
        });
        return settleStorageResult(p, actualCb);
      },
    };
  }

  function createSessionStorageArea() {
    return {
      get(query, callback) {
        return settleStorageResult(Promise.resolve(readFromMap(sessionCache, query)), callback);
      },
      set(items, callback) {
        const changes = {};
        for (const [k, v] of Object.entries(items || {})) {
          const nextVal = cloneValue(v);
          const hadOld = sessionCache.has(k);
          const oldVal = hadOld ? cloneValue(sessionCache.get(k)) : undefined;
          sessionCache.set(k, nextVal);
          changes[k] = hadOld ? { oldValue: oldVal, newValue: cloneValue(nextVal) } : { newValue: cloneValue(nextVal) };
        }
        emitStorageChanges(changes, "session", true);
        return settleStorageResult(Promise.resolve(), callback);
      },
      remove(keys, callback) {
        const changes = {};
        for (const k of Array.isArray(keys) ? keys : [keys]) {
          if (sessionCache.has(k)) {
            changes[k] = { oldValue: cloneValue(sessionCache.get(k)) };
            sessionCache.delete(k);
          }
        }
        emitStorageChanges(changes, "session", true);
        return settleStorageResult(Promise.resolve(), callback);
      },
      clear(callback) {
        const changes = {};
        for (const [k, v] of sessionCache.entries()) {
          changes[k] = { oldValue: cloneValue(v) };
        }
        sessionCache.clear();
        emitStorageChanges(changes, "session", true);
        return settleStorageResult(Promise.resolve(), callback);
      },
    };
  }

  // =========================================================================
  // Unified Message Bus & Ports (same-window hub + child iframe + BroadcastChannel)
  // =========================================================================
  function createLocalBus() {
    const messageListeners = [];
    const connectListeners = [];
    const ports = new Map();

    function addListener(owner, fn) {
      if (typeof fn === "function") {
        messageListeners.push({ owner, fn });
      }
    }

    function removeListener(owner, fn) {
      for (let i = messageListeners.length - 1; i >= 0; i -= 1) {
        if (messageListeners[i].owner === owner && messageListeners[i].fn === fn) {
          messageListeners.splice(i, 1);
        }
      }
    }

    function hasListener(owner, fn) {
      return messageListeners.some((e) => e.owner === owner && e.fn === fn);
    }

    function addConnectListener(owner, fn) {
      if (typeof fn === "function") {
        connectListeners.push({ owner, fn });
      }
    }

    function removeConnectListener(owner, fn) {
      for (let i = connectListeners.length - 1; i >= 0; i -= 1) {
        if (connectListeners[i].owner === owner && connectListeners[i].fn === fn) {
          connectListeners.splice(i, 1);
        }
      }
    }

    function dispatch(owner, message, sender, callbacks = {}) {
      const audience = messageListeners.filter((entry) => entry.owner !== owner);
      let settled = false;
      let keepOpen = false;
      const onReply = typeof callbacks.onReply === "function" ? callbacks.onReply : () => {};
      const onAck = typeof callbacks.onAck === "function" ? callbacks.onAck : () => {};
      const onError = typeof callbacks.onError === "function" ? callbacks.onError : () => {};

      const respond = (reply) => {
        if (settled) return;
        settled = true;
        onReply(reply);
      };

      for (const entry of audience) {
        let ret;
        try {
          ret = entry.fn(message, sender, respond);
        } catch (err) {
          if (!settled) {
            settled = true;
            onError(err);
          }
          return true;
        }
        if (ret === true) {
          keepOpen = true;
        }
      }

      if (keepOpen && !settled) {
        onAck();
        return true;
      }
      if (!settled) {
        settled = true;
        onReply(undefined);
        return false;
      }
      return true;
    }

    function sendMessage(owner, message, sender) {
      // Mirror non-relayed messages from hub / child iframe to satellite tabs (e.g. hd_setup_progress).
      if (bc && !message?.relayed) {
        try {
          bc.postMessage({
            kind: "broadcast_msg",
            from: owner,
            sender,
            message: cloneValue(message),
          });
        } catch {
          // Ignore non-cloneable payloads
        }
      }
      return new Promise((resolve, reject) => {
        dispatch(owner, message, sender, {
          onReply: resolve,
          onError: reject,
        });
      });
    }

    function createPortPair(portId, name, owner, sender) {
      const serverMsgEvent = makeEvent();
      const serverDiscEvent = makeEvent();
      const clientMsgEvent = makeEvent();
      const clientDiscEvent = makeEvent();
      let closed = false;

      const serverPort = {
        name,
        sender,
        onMessage: serverMsgEvent,
        onDisconnect: serverDiscEvent,
        postMessage(msg) {
          if (!closed) clientMsgEvent.fire(cloneValue(msg), serverPort);
        },
        disconnect() {
          if (closed) return;
          closed = true;
          ports.delete(portId);
          clientDiscEvent.fire(clientPort);
        },
      };

      const clientPort = {
        name,
        sender,
        onMessage: clientMsgEvent,
        onDisconnect: clientDiscEvent,
        postMessage(msg) {
          if (!closed) serverMsgEvent.fire(cloneValue(msg), serverPort);
        },
        disconnect() {
          if (closed) return;
          closed = true;
          ports.delete(portId);
          serverDiscEvent.fire(serverPort);
        },
      };

      ports.set(portId, { serverPort, clientPort, owner });
      for (const entry of [...connectListeners]) {
        if (entry.owner !== owner) {
          try {
            entry.fn(serverPort);
          } catch (err) {
            console.error("[kyaru-hachidori-shim] onConnect error:", err);
          }
        }
      }
      return clientPort;
    }

    function openRemotePort(portId, name, from, sender) {
      const msgEvent = makeEvent();
      const discEvent = makeEvent();
      let closed = false;
      const serverPort = {
        name,
        sender,
        onMessage: msgEvent,
        onDisconnect: discEvent,
        postMessage(msg) {
          if (!closed && bc) {
            bc.postMessage({ kind: "port_msg", from: contextId, portId, msg: cloneValue(msg) });
          }
        },
        disconnect() {
          if (closed) return;
          closed = true;
          ports.delete(portId);
          if (bc) {
            bc.postMessage({ kind: "port_disconnect", from: contextId, portId });
          }
        },
      };
      ports.set(portId, { serverPort, remote: true, from });
      for (const entry of [...connectListeners]) {
        if (entry.owner !== from) {
          try {
            entry.fn(serverPort);
          } catch (err) {
            console.error("[kyaru-hachidori-shim] remote onConnect error:", err);
          }
        }
      }
      return serverPort;
    }

    function handleRemotePortMsg(portId, msg) {
      const entry = ports.get(portId);
      if (entry?.serverPort && !entry.closed) {
        entry.serverPort.onMessage.fire(cloneValue(msg), entry.serverPort);
      }
    }

    function handleRemotePortDisconnect(portId) {
      const entry = ports.get(portId);
      if (!entry) return;
      ports.delete(portId);
      entry.serverPort.onDisconnect.fire(entry.serverPort);
    }

    return {
      isKyaruHub: true,
      addListener,
      removeListener,
      hasListener,
      addConnectListener,
      removeConnectListener,
      dispatch,
      sendMessage,
      createPortPair,
      openRemotePort,
      handleRemotePortMsg,
      handleRemotePortDisconnect,
    };
  }

  let sharedBus = null;
  if (isHub) {
    sharedBus = createLocalBus();
    window.__KYARU_HACHIDORI_BUS__ = sharedBus;
    window.__KYARU_SEND_AS_CONTEXT__ = function (customOwnerId, customSenderUrl, message) {
      return sharedBus.sendMessage(customOwnerId, message, senderInfo(customSenderUrl));
    };
  } else {
    try {
      if (window.parent && window.parent !== window && window.parent.__KYARU_HACHIDORI_BUS__?.isKyaruHub) {
        sharedBus = window.parent.__KYARU_HACHIDORI_BUS__;
      }
    } catch {
      sharedBus = null;
    }
  }

  const localMessageListeners = [];
  const localConnectListeners = [];
  const pendingRpc = new Map();
  const remoteClientPorts = new Map();

  if (bc) {
    bc.addEventListener("message", (event) => {
      const data = event.data;
      if (!data || data.from === contextId) return;

      if (data.kind === "storage_changed") {
        const area = data.area || "local";
        const targetMap = area === "session" ? sessionCache : localCache;
        for (const [k, delta] of Object.entries(data.changes || {})) {
          if (delta && Object.prototype.hasOwnProperty.call(delta, "newValue")) {
            targetMap.set(k, cloneValue(delta.newValue));
          } else {
            targetMap.delete(k);
          }
        }
        storageChanged.fire(cloneValue(data.changes), area);
        return;
      }

      if (isHub && sharedBus) {
        if (data.kind === "rpc_req") {
          const { msgId, from, sender, message } = data;
          sharedBus.dispatch(from, message, sender, {
            onAck() {
              bc.postMessage({ kind: "rpc_ack", from: contextId, msgId });
            },
            onReply(reply) {
              bc.postMessage({ kind: "rpc_res", from: contextId, msgId, reply: cloneValue(reply) });
            },
            onError(err) {
              bc.postMessage({
                kind: "rpc_res",
                from: contextId,
                msgId,
                error: String(err?.message || err),
              });
            },
          });
        } else if (data.kind === "port_open") {
          sharedBus.openRemotePort(data.portId, data.name, data.from, data.sender);
        } else if (data.kind === "port_msg") {
          sharedBus.handleRemotePortMsg(data.portId, data.msg);
        } else if (data.kind === "port_disconnect") {
          sharedBus.handleRemotePortDisconnect(data.portId);
        }
        return;
      }

      // Satellite iframe (e.g. settings.html)
      if (!sharedBus) {
        if (data.kind === "rpc_ack") {
          const pending = pendingRpc.get(data.msgId);
          if (pending && !pending.acked) {
            pending.acked = true;
            clearTimeout(pending.timer);
            pending.timer = setTimeout(() => {
              if (!pendingRpc.delete(data.msgId)) return;
              pending.reject(new Error("Embedded Hachidori request timed out"));
            }, 600_000);
          }
        } else if (data.kind === "rpc_res") {
          const pending = pendingRpc.get(data.msgId);
          if (!pending) return;
          pendingRpc.delete(data.msgId);
          clearTimeout(pending.timer);
          if (data.error !== undefined) pending.reject(new Error(data.error));
          else pending.resolve(data.reply);
        } else if (data.kind === "broadcast_msg") {
          const { sender, message } = data;
          for (const fn of [...localMessageListeners]) {
            try {
              fn(cloneValue(message), sender, () => {});
            } catch (err) {
              console.error("[kyaru-hachidori-shim] broadcast listener error:", err);
            }
          }
        } else if (data.kind === "port_msg") {
          const port = remoteClientPorts.get(data.portId);
          if (port) port.onMessage.fire(cloneValue(data.msg), port);
        } else if (data.kind === "port_disconnect") {
          const port = remoteClientPorts.get(data.portId);
          if (port) {
            remoteClientPorts.delete(data.portId);
            port.onDisconnect.fire(port);
          }
        }
      }
    });
  }

  function sendViaRpc(message) {
    if (!bc) {
      return Promise.resolve(undefined);
    }
    const msgId = `rpc-${contextId}-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (!pendingRpc.delete(msgId)) return;
        resolve(undefined);
      }, 2_000);
      pendingRpc.set(msgId, { resolve, reject, timer, acked: false });
      bc.postMessage({
        kind: "rpc_req",
        from: contextId,
        msgId,
        sender: senderInfo(),
        message: cloneValue(message),
      });
    });
  }

  function connectPort(connectInfo) {
    const name = typeof connectInfo === "string" ? connectInfo : String(connectInfo?.name ?? "");
    const portId = `port-${contextId}-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    if (sharedBus) {
      const port = sharedBus.createPortPair(portId, name, contextId, senderInfo());
      window.addEventListener("pagehide", () => port.disconnect(), { once: true });
      return port;
    }
    const msgEvent = makeEvent();
    const discEvent = makeEvent();
    let closed = false;
    const port = {
      name,
      sender: senderInfo(),
      onMessage: msgEvent,
      onDisconnect: discEvent,
      postMessage(msg) {
        if (!closed && bc) {
          bc.postMessage({ kind: "port_msg", from: contextId, portId, msg: cloneValue(msg) });
        }
      },
      disconnect() {
        if (closed) return;
        closed = true;
        remoteClientPorts.delete(portId);
        if (bc) {
          bc.postMessage({ kind: "port_disconnect", from: contextId, portId });
        }
      },
    };
    remoteClientPorts.set(portId, port);
    if (bc) {
      bc.postMessage({ kind: "port_open", from: contextId, portId, name, sender: senderInfo() });
    }
    window.addEventListener("pagehide", () => port.disconnect(), { once: true });
    return port;
  }

  // =========================================================================
  // fetch interception (CORS-free HTTPS downloads + AnkiConnect relay)
  // =========================================================================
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
      const u = new URL(urlStr, location.href);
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

  globalThis.fetch = async function kyaruPatchedFetch(input, init) {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.href : input?.url || "";
    if (!rawUrl || rawUrl.startsWith("blob:") || rawUrl.startsWith("data:")) {
      return origFetch(input, init);
    }

    let parsed;
    try {
      parsed = new URL(rawUrl, location.href);
    } catch {
      return origFetch(input, init);
    }

    if (parsed.origin === baseOrigin || parsed.origin === location.origin) {
      return origFetch(input, init);
    }

    // Redirect loopback AnkiConnect calls through Kyaru's Anki relay.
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

    // Route external HTTPS dictionary/index downloads through Kyaru's SSRF-hardened proxy.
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

  // =========================================================================
  // Assemble globalThis.chrome
  // =========================================================================
  const osName = (() => {
    const ua = navigator.userAgent.toLowerCase();
    if (ua.includes("win")) return "win";
    if (ua.includes("mac")) return "mac";
    return "linux";
  })();

  const chrome = {
    runtime: {
      id: EXT_ID,
      lastError: undefined,
      getURL: resolveUrl,
      getManifest() {
        return cloneValue(MANIFEST);
      },
      getPlatformInfo(callback) {
        const p = Promise.resolve({ os: osName, arch: "x86-64", nacl_arch: "x86-64" });
        if (typeof callback === "function") {
          p.then(callback);
          return undefined;
        }
        return p;
      },
      reload() {
        location.reload();
      },
      openOptionsPage() {
        try {
          window.parent?.postMessage({ channel: "kyaru-hachidori-rpc", kind: "open_settings" }, "*");
        } catch {
          // ignore
        }
        return Promise.resolve();
      },
      sendMessage(message, callback) {
        const p = sharedBus
          ? sharedBus.sendMessage(contextId, message, senderInfo())
          : sendViaRpc(message);
        if (typeof callback === "function") {
          p.then(
            (reply) => callback(reply),
            (err) => {
              chrome.runtime.lastError = { message: String(err?.message || err) };
              try {
                callback(undefined);
              } finally {
                chrome.runtime.lastError = undefined;
              }
            },
          );
          return undefined;
        }
        return p;
      },
      connect: connectPort,
      onMessage: {
        addListener(fn) {
          if (sharedBus) sharedBus.addListener(contextId, fn);
          else if (!localMessageListeners.includes(fn)) localMessageListeners.push(fn);
        },
        removeListener(fn) {
          if (sharedBus) sharedBus.removeListener(contextId, fn);
          else {
            const i = localMessageListeners.indexOf(fn);
            if (i >= 0) localMessageListeners.splice(i, 1);
          }
        },
        hasListener(fn) {
          return sharedBus
            ? sharedBus.hasListener(contextId, fn)
            : localMessageListeners.includes(fn);
        },
      },
      onConnect: {
        addListener(fn) {
          if (sharedBus) sharedBus.addConnectListener(contextId, fn);
          else if (!localConnectListeners.includes(fn)) localConnectListeners.push(fn);
        },
        removeListener(fn) {
          if (sharedBus) sharedBus.removeConnectListener(contextId, fn);
          else {
            const i = localConnectListeners.indexOf(fn);
            if (i >= 0) localConnectListeners.splice(i, 1);
          }
        },
      },
      onInstalled: makeEvent(),
      onStartup: makeEvent(),
      onSuspend: makeEvent(),
    },
    storage: {
      local: createLocalStorageArea(),
      session: createSessionStorageArea(),
      onChanged: storageChanged,
    },
    tabs: {
      query: async () => [],
      create: async (opts) => ({ id: 1, url: opts?.url || "" }),
      update: async (id, opts) => ({ id: id ?? 1, url: opts?.url || "" }),
      sendMessage: async () => undefined,
      getZoom: async () => 1,
      onRemoved: makeEvent(),
      onUpdated: makeEvent(),
    },
    permissions: {
      contains: async () => false,
      request: async () => false,
      remove: async () => false,
      onAdded: makeEvent(),
      onRemoved: makeEvent(),
    },
    commands: {
      getAll: async () => [],
      onCommand: makeEvent(),
    },
    downloads: {
      onChanged: makeEvent(),
    },
    scripting: {
      getRegisteredContentScripts: async () => [],
      registerContentScripts: async () => {},
      unregisterContentScripts: async () => {},
    },
    action: {
      setTitle: async () => {},
      setBadgeText: async () => {},
      setBadgeBackgroundColor: async () => {},
      setIcon: async () => {},
    },
  };

  // Intentionally leave chrome.offscreen, chrome.runtime.getContexts, and chrome.alarms undefined.
  globalThis.chrome = chrome;
  void ensureStorageReady();
})();
