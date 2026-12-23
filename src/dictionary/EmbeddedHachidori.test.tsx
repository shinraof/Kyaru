import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { TelemetrySettingsModal } from "../settings/TelemetrySettingsModal";
import { ThemeProvider } from "../theme/ThemeContext";
import { DictionaryPopup } from "./DictionaryPopup";
import {
  HachidoriRuntimeProvider,
  type HachidoriRuntimeContextValue,
} from "./embeddedRuntime";

afterEach(() => {
  cleanup();
});

function makeRuntimeOverride(
  overrides: Partial<HachidoriRuntimeContextValue> = {},
): HachidoriRuntimeContextValue {
  return {
    config: {
      enabled: true,
      mode: "embedded",
      embeddedPort: 19638,
      endpoint: "http://127.0.0.1:19633",
      scanLength: 16,
      triggerMode: "shift_hover",
      ankiDeck: "",
      ankiModel: "",
    },
    hostStatus: {
      installed: true,
      version: "0.6.0",
      pinnedVersion: "0.6.0",
      running: true,
      origin: "http://127.0.0.1:19638",
      hostUrl: "http://127.0.0.1:19638/__kyaru_host.html",
      settingsUrl: "http://127.0.0.1:19638/settings.html",
      port: 19638,
      extDir: null,
      lastError: null,
    },
    engineStatus: {
      ready: true,
      loading: false,
      dictionaryCount: 1,
      storageBackend: "OPFS",
      threaded: true,
      version: "0.6.0",
      dictionaries: [
        {
          id: "jmdict",
          title: "JMdict",
          revision: "2026-01",
          enabled: true,
          termCount: 205000,
        },
      ],
      error: null,
    },
    isEmbeddedMode: true,
    iframeReady: true,
    lookupTerms: vi.fn().mockResolvedValue({
      query: "製紙",
      matchedLength: 2,
      entries: [
        {
          headword: "製紙",
          reading: "せいし",
          deinflectionTrace: [],
          tags: ["n"],
          pitchAccents: [{ dictionary: "Kanjium", positions: [0] }],
          frequencies: [{ dictionary: "JPDB", displayValue: "14,200" }],
          definitions: [
            {
              dictionary: "JMdict",
              tags: ["n"],
              glosses: ["papermaking; paper manufacturing"],
            },
          ],
        },
      ],
    }),
    installRecommended: vi.fn().mockResolvedValue({ ok: true }),
    importDictionaryFile: vi.fn().mockResolvedValue({ ok: true }),
    refreshRuntime: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("Embedded Hachidori runtime integration", () => {
  it("looks up via embedded runtime without calling relay, mines to Anki, and emits telemetry on close", async () => {
    const services = createMockServices();
    const relayLookupSpy = vi.spyOn(services, "lookupDictionaryTerms");
    const mineSpy = vi.spyOn(services, "mineDictionaryEntry");
    const breakSpy = vi.spyOn(services, "ingestBreakEvent");
    const lookupTelemetrySpy = vi.spyOn(services, "ingestLookupEvent");
    const runtime = makeRuntimeOverride();

    const { unmount } = render(
      <HachidoriRuntimeProvider services={services} testOverrideRuntime={runtime}>
        <DictionaryPopup
          services={services}
          context={{
            query: "製紙",
            sentence: "製紙工場を見学した。",
            workUid: "work-bookworm",
          }}
          onClose={vi.fn()}
        />
      </HachidoriRuntimeProvider>,
    );

    expect(await screen.findByText("papermaking; paper manufacturing")).toBeTruthy();
    expect(runtime.lookupTerms).toHaveBeenCalledWith("製紙", 16);
    expect(relayLookupSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Mine to Anki/i }));
    await waitFor(() => {
      expect(mineSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          headword: "製紙",
          reading: "せいし",
          workUid: "work-bookworm",
        }),
      );
    });
    expect(await screen.findByText("Mined")).toBeTruthy();

    unmount();
    expect(lookupTelemetrySpy).toHaveBeenCalledWith(
      expect.objectContaining({
        headword: "製紙",
        reading: "せいし",
        contextSentence: "製紙工場を見学した。",
        workUid: "work-bookworm",
      }),
    );
    expect(breakSpy).toHaveBeenCalledWith(
      expect.objectContaining({ kind: "lookup_close", workUid: "work-bookworm" }),
    );
  });

  it("shows actionable install error when embedded mode is enabled but not installed", async () => {
    const services = createMockServices();
    const relayLookupSpy = vi.spyOn(services, "lookupDictionaryTerms");
    const runtime = makeRuntimeOverride({
      hostStatus: {
        installed: false,
        version: null,
        pinnedVersion: "0.6.0",
        running: false,
        origin: null,
        hostUrl: null,
        settingsUrl: null,
        port: 19638,
        extDir: null,
        lastError: null,
      },
      engineStatus: null,
      iframeReady: false,
    });

    render(
      <HachidoriRuntimeProvider services={services} testOverrideRuntime={runtime}>
        <DictionaryPopup
          services={services}
          context={{ query: "製紙" }}
          onClose={vi.fn()}
        />
      </HachidoriRuntimeProvider>,
    );

    expect(
      await screen.findByText(/Embedded Hachidori is not installed yet/i),
    ).toBeTruthy();
    expect(runtime.lookupTerms).not.toHaveBeenCalled();
    expect(relayLookupSpy).not.toHaveBeenCalled();
  });

  it("uses External Relay lookupDictionaryTerms when not in embedded mode", async () => {
    const services = createMockServices();
    const relayLookupSpy = vi.spyOn(services, "lookupDictionaryTerms");
    const runtime = makeRuntimeOverride({
      isEmbeddedMode: false,
      config: {
        enabled: true,
        mode: "relay",
        embeddedPort: 19638,
        endpoint: "http://127.0.0.1:19633",
        scanLength: 16,
        triggerMode: "shift_hover",
        ankiDeck: "",
        ankiModel: "",
      },
    });

    render(
      <HachidoriRuntimeProvider services={services} testOverrideRuntime={runtime}>
        <DictionaryPopup
          services={services}
          context={{ query: "製紙" }}
          onClose={vi.fn()}
        />
      </HachidoriRuntimeProvider>,
    );

    expect(await screen.findByText("papermaking; paper manufacturing")).toBeTruthy();
    expect(relayLookupSpy).toHaveBeenCalledWith({ text: "製紙" });
    expect(runtime.lookupTerms).not.toHaveBeenCalled();
  });

  it("switches to Embedded mode, installs Hachidori, and toggles the inline settings iframe", async () => {
    const services = createMockServices();
    await services.uninstallEmbeddedHachidori();
    await services.updateDictionaryConfig({
      enabled: true,
      mode: "relay",
      embeddedPort: 19638,
      endpoint: "http://127.0.0.1:19633",
      scanLength: 16,
      triggerMode: "shift_hover",
      ankiDeck: "",
      ankiModel: "",
    });
    const installSpy = vi.spyOn(services, "installEmbeddedHachidori");
    const updateCfgSpy = vi.spyOn(services, "updateDictionaryConfig");
    const runtime = makeRuntimeOverride({ isEmbeddedMode: false });

    render(
      <ThemeProvider services={services}>
        <HachidoriRuntimeProvider services={services} testOverrideRuntime={runtime}>
          <TelemetrySettingsModal services={services} onClose={vi.fn()} />
        </HachidoriRuntimeProvider>
      </ThemeProvider>,
    );

    fireEvent.click(await screen.findByRole("button", { name: /^Hachidori$/i }));
    fireEvent.click(await screen.findByRole("button", { name: /Embedded \(In-App Wasm\)/i }));

    const installBtn = await screen.findByRole("button", {
      name: /Install Hachidori 0\.6\.0/i,
    });
    fireEvent.click(installBtn);

    await waitFor(() => {
      expect(installSpy).toHaveBeenCalledTimes(1);
      expect(updateCfgSpy).toHaveBeenCalledWith(
        expect.objectContaining({ mode: "embedded", enabled: true }),
      );
    });
    expect(runtime.refreshRuntime).toHaveBeenCalled();

    const openSettingsBtn = await screen.findByRole("button", {
      name: /Open Hachidori Settings/i,
    });
    fireEvent.click(openSettingsBtn);

    const iframe = await screen.findByTitle("Hachidori Settings");
    expect(iframe.getAttribute("src")).toContain("/settings.html");
  });
});
