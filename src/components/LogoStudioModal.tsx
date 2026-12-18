import { useState } from "react";
import { Check, Copy, Download, X } from "lucide-react";
import { buildStandaloneKyaruSvg, KyaruLogo, type KyaruLogoVariant } from "./KyaruLogo";

interface LogoStudioModalProps {
  onClose: () => void;
}

type LogoPreset = "emblem" | "badge" | "mono";
type BackdropMode = "dark" | "light" | "neutral";

export function LogoStudioModal({ onClose }: LogoStudioModalProps) {
  const [preset, setPreset] = useState<LogoPreset>("emblem");
  const [backdrop, setBackdrop] = useState<BackdropMode>("dark");
  const [copied, setCopied] = useState(false);

  const variant: KyaruLogoVariant = preset === "mono" ? "mono" : "color";
  const badge = preset === "badge";

  const stageClasses: Record<BackdropMode, string> = {
    dark: "bg-[#111520] text-[#E6EBFA]",
    light: "bg-[#F5F6FA] text-[#1D222B]",
    neutral: "bg-[#8D96A5] text-[#161B24]",
  };

  const getSvgString = () =>
    buildStandaloneKyaruSvg({
      variant,
      badge,
      monoColor: backdrop === "dark" ? "#E6EBFA" : "#1D222B",
      monoSurface: backdrop === "dark" ? "#111520" : "#F5F6FA",
    });

  const handleDownloadSvg = () => {
    const svg = getSvgString();
    const blob = new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `kyaru-logo-${preset}.svg`;
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
  };

  const handleCopySvg = async () => {
    try {
      await navigator.clipboard.writeText(getSvgString());
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="m3-card-28 animate-pop-spring w-full max-w-2xl overflow-hidden shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-6 py-4">
          <div className="flex items-center gap-3">
            <KyaruLogo badge className="h-9 w-9 shrink-0" />
            <div>
              <h2 className="text-base font-semibold text-[var(--m3-on-surface)]">
                Kyaru Vector Logo
              </h2>
              <p className="text-xs text-[var(--m3-on-surface-variant)]">
                Scalable SVG emblem crafted from the plushy head &amp; face
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close logo preview"
            className="flex h-9 w-9 items-center justify-center rounded-full bg-[var(--m3-surface)] text-[var(--m3-on-surface-variant)] transition hover:bg-[var(--m3-surface-high)] hover:text-[var(--m3-on-surface)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid gap-5 p-6 md:grid-cols-[1.3fr_1fr]">
          {/* Primary Vector Preview Stage */}
          <div className="flex flex-col gap-3">
            <div
              className={`flex h-64 items-center justify-center rounded-[22px] border border-[var(--border-subtle)] p-6 transition-colors ${stageClasses[backdrop]}`}
            >
              <KyaruLogo variant={variant} badge={badge} className="h-52 w-52 drop-shadow-md" />
            </div>

            {/* Multi-size Crispness Strip */}
            <div className="m3-card-20 flex items-center justify-between px-4 py-3">
              <span className="text-xs font-medium text-[var(--m3-on-surface-variant)]">
                Scale preview
              </span>
              <div className="flex items-end gap-3.5">
                <div className="flex flex-col items-center gap-1">
                  <KyaruLogo variant={variant} badge={badge} className="h-4 w-4" />
                  <span className="text-[10px] text-[var(--m3-on-surface-variant)]">16</span>
                </div>
                <div className="flex flex-col items-center gap-1">
                  <KyaruLogo variant={variant} badge={badge} className="h-7 w-7" />
                  <span className="text-[10px] text-[var(--m3-on-surface-variant)]">28</span>
                </div>
                <div className="flex flex-col items-center gap-1">
                  <KyaruLogo variant={variant} badge={badge} className="h-11 w-11" />
                  <span className="text-[10px] text-[var(--m3-on-surface-variant)]">44</span>
                </div>
                <div className="flex flex-col items-center gap-1">
                  <KyaruLogo variant={variant} badge={badge} className="h-14 w-14" />
                  <span className="text-[10px] text-[var(--m3-on-surface-variant)]">56</span>
                </div>
              </div>
            </div>
          </div>

          {/* Controls & Export Actions */}
          <div className="flex flex-col justify-between gap-4">
            <div className="flex flex-col gap-4">
              <div>
                <p className="mb-2 text-xs font-semibold text-[var(--m3-on-surface-variant)]">
                  Logo style
                </p>
                <div className="m3-connected-group w-full justify-between">
                  {(
                    [
                      { id: "emblem", label: "Emblem" },
                      { id: "badge", label: "App Icon" },
                      { id: "mono", label: "Mono" },
                    ] as const
                  ).map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      data-active={preset === item.id}
                      onClick={() => setPreset(item.id)}
                      className="m3-connected-btn flex-1 px-3 py-1.5 text-xs cursor-pointer"
                    >
                      {item.label}
                    </button>
                  ))}
                </div>
              </div>

              <div>
                <p className="mb-2 text-xs font-semibold text-[var(--m3-on-surface-variant)]">
                  Preview surface
                </p>
                <div className="m3-connected-group w-full justify-between">
                  {(
                    [
                      { id: "dark", label: "Dark" },
                      { id: "light", label: "Light" },
                      { id: "neutral", label: "Mid" },
                    ] as const
                  ).map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      data-active={backdrop === item.id}
                      onClick={() => setBackdrop(item.id)}
                      className="m3-connected-btn flex-1 px-3 py-1.5 text-xs cursor-pointer"
                    >
                      {item.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="m3-card-20 p-3.5 text-xs leading-relaxed text-[var(--m3-on-surface-variant)]">
                Saved to <span className="font-mono text-[var(--m3-on-surface)]">/kyaru-logo.svg</span> and wired into the app brand crest and browser favicon.
              </div>
            </div>

            <div className="flex flex-col gap-2">
              <button
                type="button"
                onClick={handleDownloadSvg}
                className="flex w-full items-center justify-center gap-2 rounded-full bg-[var(--m3-primary)] px-4 py-2.5 text-xs font-semibold text-[var(--m3-on-primary)] transition hover:opacity-95 cursor-pointer"
              >
                <Download className="h-4 w-4" />
                Download SVG
              </button>
              <button
                type="button"
                onClick={() => void handleCopySvg()}
                className="flex w-full items-center justify-center gap-2 rounded-full bg-[var(--m3-surface-high)] px-4 py-2.5 text-xs font-semibold text-[var(--m3-on-surface)] transition hover:bg-[var(--m3-surface-highest)] cursor-pointer"
              >
                {copied ? <Check className="h-4 w-4 text-[var(--m3-success)]" /> : <Copy className="h-4 w-4" />}
                {copied ? "Copied SVG markup" : "Copy SVG code"}
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
