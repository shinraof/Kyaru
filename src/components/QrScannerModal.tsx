import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Camera, CameraOff, ClipboardPaste, Loader2, X } from "lucide-react";

interface DetectedBarcode {
  rawValue?: string;
}

interface BarcodeDetectorLike {
  detect(source: HTMLVideoElement): Promise<DetectedBarcode[]>;
}

interface BarcodeDetectorConstructor {
  new (options?: { formats?: string[] }): BarcodeDetectorLike;
}

export interface QrScannerModalProps {
  onDetected: (pairingUri: string) => void;
  onClose: () => void;
}

function getBarcodeDetectorCtor(): BarcodeDetectorConstructor | null {
  if (typeof window === "undefined") return null;
  const ctor = (
    window as unknown as { BarcodeDetector?: BarcodeDetectorConstructor }
  ).BarcodeDetector;
  return typeof ctor === "function" ? ctor : null;
}

export function QrScannerModal({ onDetected, onClose }: QrScannerModalProps) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const streamRef = useRef<MediaStream | null>(null);
  const rafRef = useRef<number | null>(null);
  const detectedOnceRef = useRef(false);

  const [cameraState, setCameraState] = useState<
    "starting" | "scanning" | "unavailable"
  >("starting");
  const [cameraMessage, setCameraMessage] = useState<string | null>(null);
  const [manualUri, setManualUri] = useState("");
  const [manualError, setManualError] = useState<string | null>(null);

  const stopCamera = useCallback(() => {
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    const stream = streamRef.current;
    if (stream) {
      for (const track of stream.getTracks()) {
        try {
          track.stop();
        } catch {
          // Ignore track stop failures on teardown
        }
      }
      streamRef.current = null;
    }
    if (videoRef.current) {
      videoRef.current.srcObject = null;
    }
  }, []);

  const handleClose = useCallback(() => {
    stopCamera();
    onClose();
  }, [onClose, stopCamera]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        handleClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleClose]);

  useEffect(() => {
    let active = true;
    const DetectorCtor = getBarcodeDetectorCtor();

    if (
      typeof navigator === "undefined" ||
      !navigator.mediaDevices ||
      typeof navigator.mediaDevices.getUserMedia !== "function"
    ) {
      setCameraState("unavailable");
      setCameraMessage(
        "Camera access is not available on this device. Paste the pairing link below instead.",
      );
      return () => {
        stopCamera();
      };
    }

    if (!DetectorCtor) {
      setCameraState("unavailable");
      setCameraMessage(
        "Live QR detection is not supported by this WebView. Copy the pairing link on your Host and paste it below.",
      );
      return () => {
        stopCamera();
      };
    }

    const start = async () => {
      try {
        const stream = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: "environment" },
          audio: false,
        });
        if (!active) {
          for (const t of stream.getTracks()) t.stop();
          return;
        }
        streamRef.current = stream;
        const video = videoRef.current;
        if (video) {
          video.srcObject = stream;
          await video.play().catch(() => {});
        }
        setCameraState("scanning");
        setCameraMessage(null);

        const detector = new DetectorCtor({ formats: ["qr_code"] });
        let lastScanAt = 0;

        const tick = (ts: number) => {
          if (!active || detectedOnceRef.current) return;
          const v = videoRef.current;
          if (v && v.readyState >= 2 && ts - lastScanAt >= 200) {
            lastScanAt = ts;
            void detector
              .detect(v)
              .then((codes) => {
                if (!active || detectedOnceRef.current) return;
                for (const code of codes) {
                  const raw = code.rawValue?.trim() ?? "";
                  if (raw.startsWith("kyaru://pair?")) {
                    detectedOnceRef.current = true;
                    stopCamera();
                    onDetected(raw);
                    return;
                  }
                }
              })
              .catch(() => {
                // Ignore transient frame decode failures
              });
          }
          rafRef.current = window.requestAnimationFrame(tick);
        };
        rafRef.current = window.requestAnimationFrame(tick);
      } catch (err) {
        if (!active) return;
        setCameraState("unavailable");
        const reason = err instanceof Error ? err.message : String(err);
        setCameraMessage(
          `Could not open camera (${reason}). Paste the pairing link below instead.`,
        );
      }
    };

    void start();

    return () => {
      active = false;
      stopCamera();
    };
  }, [onDetected, stopCamera]);

  const handleManualSubmit = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = manualUri.trim();
    if (!trimmed.startsWith("kyaru://pair?")) {
      setManualError("Pairing links start with kyaru://pair?...");
      return;
    }
    setManualError(null);
    stopCamera();
    onDetected(trimmed);
  };

  return (
    <div
      className="fixed inset-0 z-[90] flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
      aria-label="Scan Kyaru Connect QR Code"
      onClick={(e) => {
        if (e.target === e.currentTarget) handleClose();
      }}
    >
      <div className="w-full max-w-md overflow-hidden rounded-2xl border border-[var(--border-subtle)] bg-[var(--m3-surface-low)] divide-y divide-[var(--border-subtle)] text-xs text-[var(--m3-on-surface)] shadow-2xl">
        {/* Header */}
        <div className="flex items-center justify-between gap-3 px-5 py-3.5">
          <div className="flex items-center gap-2">
            <Camera className="h-4 w-4 text-[var(--m3-primary)]" />
            <h2 className="text-sm font-semibold text-[var(--m3-on-surface)]">
              Scan Pairing QR Code
            </h2>
          </div>
          <button
            type="button"
            onClick={handleClose}
            aria-label="Close QR scanner"
            className="rounded-full p-1 text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Camera viewport */}
        <div className="space-y-3 p-5">
          {cameraState !== "unavailable" ? (
            <div className="relative aspect-square w-full overflow-hidden rounded-xl border border-[var(--border-subtle)] bg-black">
              <video
                ref={videoRef}
                playsInline
                muted
                className="h-full w-full object-cover"
              />
              {cameraState === "starting" && (
                <div className="absolute inset-0 flex items-center justify-center gap-2 bg-black/70 text-xs text-white">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  <span>Starting camera…</span>
                </div>
              )}
              {cameraState === "scanning" && (
                <div className="pointer-events-none absolute inset-6 rounded-xl border-2 border-white/75" />
              )}
            </div>
          ) : (
            <div className="flex items-start gap-2.5 py-2 text-xs text-[var(--m3-on-surface-variant)]">
              <CameraOff className="mt-0.5 h-4 w-4 shrink-0 text-[var(--m3-on-surface-variant)]" />
              <p>{cameraMessage}</p>
            </div>
          )}

          {cameraState === "scanning" && (
            <p className="text-[11px] text-[var(--m3-on-surface-variant)]">
              Point your camera at the QR code shown under Settings → Kyaru
              Connect on your Host.
            </p>
          )}
        </div>

        {/* Paste fallback */}
        <form onSubmit={handleManualSubmit} className="space-y-2.5 p-5">
          <label
            htmlFor="qr-scanner-paste-uri"
            className="flex items-center gap-1.5 font-medium text-[var(--m3-on-surface)]"
          >
            <ClipboardPaste className="h-3.5 w-3.5 text-[var(--m3-on-surface-variant)]" />
            <span>Or paste pairing link</span>
          </label>
          <div className="flex items-center gap-2">
            <input
              id="qr-scanner-paste-uri"
              type="text"
              value={manualUri}
              onChange={(e) => {
                setManualUri(e.target.value);
                setManualError(null);
              }}
              placeholder="kyaru://pair?v=1&..."
              className="h-9 min-w-0 flex-1 rounded-xl border border-[var(--border-subtle)] bg-[var(--m3-surface)] px-3 font-mono text-xs text-[var(--m3-on-surface)] placeholder:text-[var(--m3-on-surface-variant)] focus:border-[var(--m3-primary)] focus:outline-none"
            />
            <button
              type="submit"
              disabled={!manualUri.trim()}
              className="h-9 shrink-0 rounded-xl bg-[var(--m3-primary)] px-4 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              Pair
            </button>
          </div>
          {manualError && (
            <p className="text-[11px] text-[var(--danger)]">{manualError}</p>
          )}
        </form>
      </div>
    </div>
  );
}
