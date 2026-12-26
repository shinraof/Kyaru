import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  AppServices,
  DictionaryConfig,
  DictionaryLookupResponse,
  EmbeddedHachidoriEngineStatus,
  EmbeddedHachidoriStatus,
} from "../services/types";
import { mapHachidoriLookupResult } from "./hachidoriMapper";

export interface HachidoriRuntimeContextValue {
  config: DictionaryConfig | null;
  hostStatus: EmbeddedHachidoriStatus | null;
  engineStatus: EmbeddedHachidoriEngineStatus | null;
  isEmbeddedMode: boolean;
  iframeReady: boolean;
  lookupTerms: (text: string, scanLength?: number) => Promise<DictionaryLookupResponse>;
  installRecommended: (sourceIds: string[]) => Promise<unknown>;
  importDictionaryFile: (file: File) => Promise<unknown>;
  refreshRuntime: () => Promise<void>;
}

const HachidoriRuntimeContext = createContext<HachidoriRuntimeContextValue | null>(null);

export function useHachidoriRuntime(): HachidoriRuntimeContextValue | null {
  return useContext(HachidoriRuntimeContext);
}

interface PendingRpc {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: number;
}

export interface HachidoriRuntimeProviderProps {
  services: AppServices;
  children: ReactNode;
  /** Optional override for deterministic Vitest testing. */
  testOverrideRuntime?: HachidoriRuntimeContextValue;
}

export function HachidoriRuntimeProvider({
  services,
  children,
  testOverrideRuntime,
}: HachidoriRuntimeProviderProps) {
  const [config, setConfig] = useState<DictionaryConfig | null>(null);
  const [hostStatus, setHostStatus] = useState<EmbeddedHachidoriStatus | null>(null);
  const [engineStatus, setEngineStatus] = useState<EmbeddedHachidoriEngineStatus | null>(null);
  const [iframeReady, setIframeReady] = useState(false);

  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const iframeReadyRef = useRef(false);
  const readyWaitersRef = useRef<Array<() => void>>([]);
  const pendingRef = useRef<Map<string, PendingRpc>>(new Map());
  const nextRpcIdRef = useRef(1);

  const hostOrigin = useMemo(() => {
    if (!hostStatus?.hostUrl) return null;
    try {
      return new URL(hostStatus.hostUrl, window.location.href).origin;
    } catch {
      return null;
    }
  }, [hostStatus?.hostUrl]);

  const sendRpc = useCallback(
    (method: string, params: Record<string, unknown> = {}, timeoutMs = 15_000): Promise<unknown> => {
      const win = iframeRef.current?.contentWindow;
      if (!win || !hostOrigin) {
        return Promise.reject(new Error("Embedded Hachidori host is not running"));
      }
      const id = `rpc-${nextRpcIdRef.current++}`;
      return new Promise((resolve, reject) => {
        const timer = window.setTimeout(() => {
          if (!pendingRef.current.delete(id)) return;
          reject(new Error(`Embedded Hachidori ${method} timed out`));
        }, timeoutMs);
        pendingRef.current.set(id, { resolve, reject, timer });
        win.postMessage(
          {
            channel: "kyaru-hachidori-rpc",
            kind: "req",
            id,
            method,
            params,
          },
          hostOrigin,
        );
      });
    },
    [hostOrigin],
  );

  const waitForReady = useCallback((maxWaitMs = 4000): Promise<void> => {
    if (iframeReadyRef.current) return Promise.resolve();
    return new Promise((resolve, reject) => {
      const timer = window.setTimeout(() => {
        readyWaitersRef.current = readyWaitersRef.current.filter((w) => w !== onReady);
        reject(new Error("Embedded Hachidori is still starting — try again in a moment"));
      }, maxWaitMs);
      const onReady = () => {
        window.clearTimeout(timer);
        resolve();
      };
      readyWaitersRef.current.push(onReady);
    });
  }, []);

  const pollEngineStatus = useCallback(async () => {
    if (!iframeReadyRef.current) return;
    try {
      const res = (await sendRpc("status", {}, 8000)) as EmbeddedHachidoriEngineStatus;
      if (res && typeof res === "object") {
        setEngineStatus(res);
      }
    } catch {
      // Non-fatal while engine initializes
    }
  }, [sendRpc]);

  const refreshRuntime = useCallback(async () => {
    const [cfg, status] = await Promise.all([
      services.getDictionaryConfig().catch(() => null),
      services.getEmbeddedHachidoriStatus().catch(() => null),
    ]);
    if (cfg) setConfig(cfg);
    if (status) setHostStatus(status);
    if (iframeReadyRef.current) {
      await pollEngineStatus();
    }
  }, [pollEngineStatus, services]);

  useEffect(() => {
    if (testOverrideRuntime) return;
    void refreshRuntime();
  }, [refreshRuntime, testOverrideRuntime]);

  // Listen for origin-verified RPC responses & ready events from the hidden host iframe
  useEffect(() => {
    if (testOverrideRuntime) return;
    const onMessage = (event: MessageEvent) => {
      const win = iframeRef.current?.contentWindow;
      if (!win || event.source !== win) return;
      if (hostOrigin && event.origin !== hostOrigin) return;
      const data = event.data as Record<string, unknown> | null;
      if (!data || data.channel !== "kyaru-hachidori-rpc") return;

      if (data.kind === "ready") {
        iframeReadyRef.current = true;
        setIframeReady(true);
        const waiters = readyWaitersRef.current.splice(0);
        for (const w of waiters) w();
        void pollEngineStatus();
        return;
      }

      if (data.kind === "res" && typeof data.id === "string") {
        const entry = pendingRef.current.get(data.id);
        if (!entry) return;
        pendingRef.current.delete(data.id);
        window.clearTimeout(entry.timer);
        if (data.ok === true) {
          entry.resolve(data.result);
        } else {
          entry.reject(new Error(String(data.error || "Embedded Hachidori RPC error")));
        }
      }
    };

    window.addEventListener("message", onMessage);
    return () => {
      window.removeEventListener("message", onMessage);
    };
  }, [hostOrigin, pollEngineStatus, testOverrideRuntime]);

  const shouldMountHost = Boolean(
    !testOverrideRuntime &&
      config?.enabled &&
      config.mode === "embedded" &&
      hostStatus?.installed &&
      hostStatus.running &&
      hostStatus.hostUrl,
  );

  // Reset ready flag when host URL changes or unmounts
  useEffect(() => {
    if (testOverrideRuntime) return;
    iframeReadyRef.current = false;
    setIframeReady(false);
    setEngineStatus(null);
    const reason = shouldMountHost
      ? "Embedded Hachidori host reloaded"
      : "Embedded Hachidori host unmounted";
    for (const [, p] of pendingRef.current) {
      window.clearTimeout(p.timer);
      p.reject(new Error(reason));
    }
    pendingRef.current.clear();
  }, [shouldMountHost, hostStatus?.hostUrl, testOverrideRuntime]);

  const lookupTerms = useCallback(
    async (text: string, scanLength?: number): Promise<DictionaryLookupResponse> => {
      await waitForReady(4000);
      const raw = await sendRpc(
        "lookup",
        {
          text,
          scanLength: scanLength ?? config?.scanLength ?? 16,
          maxResults: 12,
        },
        12_000,
      );
      return mapHachidoriLookupResult(text, raw);
    },
    [config?.scanLength, sendRpc, waitForReady],
  );

  const installRecommended = useCallback(
    async (sourceIds: string[]) => {
      await waitForReady(6000);
      const res = await sendRpc("installRecommended", { sourceIds }, 120_000);
      await pollEngineStatus();
      return res;
    },
    [pollEngineStatus, sendRpc, waitForReady],
  );

  const importDictionaryFile = useCallback(
    async (file: File) => {
      await waitForReady(6000);
      const buf = await file.arrayBuffer();
      const res = await sendRpc(
        "importArchive",
        {
          fileName: file.name,
          bytes: buf,
        },
        300_000,
      );
      await pollEngineStatus();
      return res;
    },
    [pollEngineStatus, sendRpc, waitForReady],
  );

  const isEmbeddedMode = Boolean(config?.mode === "embedded");

  const activeLookupTerms = testOverrideRuntime?.lookupTerms ?? lookupTerms;
  useEffect(() => {
    if (typeof services.subscribeConnectDictLookupRequests !== "function") {
      return;
    }
    let active = true;
    const unsub = services.subscribeConnectDictLookupRequests((req) => {
      if (!active) return;
      void activeLookupTerms(req.text, req.scanLength)
        .then((response) => {
          if (!active) return;
          return services.respondConnectDictionaryLookup({
            requestId: req.requestId,
            response,
            error: null,
          });
        })
        .catch((err) => {
          if (!active) return;
          return services.respondConnectDictionaryLookup({
            requestId: req.requestId,
            response: null,
            error: err instanceof Error ? err.message : String(err),
          });
        })
        .catch(() => {
          // Ignore transport failure when replying to expired Host lookup request
        });
    });
    return () => {
      active = false;
      unsub();
    };
  }, [activeLookupTerms, services]);

  const value = useMemo<HachidoriRuntimeContextValue>(
    () =>
      testOverrideRuntime ?? {
        config,
        hostStatus,
        engineStatus,
        isEmbeddedMode,
        iframeReady,
        lookupTerms,
        installRecommended,
        importDictionaryFile,
        refreshRuntime,
      },
    [
      config,
      engineStatus,
      hostStatus,
      iframeReady,
      importDictionaryFile,
      installRecommended,
      isEmbeddedMode,
      lookupTerms,
      refreshRuntime,
      testOverrideRuntime,
    ],
  );

  return (
    <HachidoriRuntimeContext.Provider value={value}>
      {children}
      {shouldMountHost && hostStatus?.hostUrl && (
        <iframe
          key={hostStatus.hostUrl}
          ref={iframeRef}
          src={hostStatus.hostUrl}
          title="Kyaru Embedded Hachidori Runtime"
          aria-hidden="true"
          tabIndex={-1}
          className="pointer-events-none fixed -left-[9999px] top-0 h-px w-px border-0 opacity-0"
        />
      )}
    </HachidoriRuntimeContext.Provider>
  );
}
