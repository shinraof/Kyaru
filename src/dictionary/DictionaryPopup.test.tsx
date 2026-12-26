import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { DictionaryPopup } from "./DictionaryPopup";

afterEach(() => {
  cleanup();
});

describe("DictionaryPopup (Hachidori Relay Bridge)", () => {
  it("looks up a term, renders pitch/frequency/glosses, mines to Anki, and emits lookup telemetry on close", async () => {
    const services = createMockServices();
    const breakSpy = vi.spyOn(services, "ingestBreakEvent");
    const lookupSpy = vi.spyOn(services, "ingestLookupEvent");
    const mineSpy = vi.spyOn(services, "mineDictionaryEntry");
    const onClose = vi.fn();

    const { unmount } = render(
      <DictionaryPopup
        services={services}
        context={{
          query: "製紙",
          sentence: "製紙工場を見学した。",
          workUid: "work-bookworm",
          anchor: { x: 120, y: 120 },
        }}
        onClose={onClose}
      />,
    );

    // Emits lookup_open on mount
    expect(breakSpy).toHaveBeenCalledWith(
      expect.objectContaining({ kind: "lookup_open", workUid: "work-bookworm" }),
    );

    // Renders dictionary definition, reading, pitch accent, and frequency
    expect(await screen.findByText("papermaking; paper manufacturing")).toBeTruthy();
    expect(screen.getByText("せいし")).toBeTruthy();
    expect(screen.getByText("[0]")).toBeTruthy();
    expect(screen.getByText(/JPDB: 14,200/i)).toBeTruthy();

    // 1-click Mine to Anki
    fireEvent.click(screen.getByRole("button", { name: /Mine to Anki/i }));
    await waitFor(() => {
      expect(mineSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          headword: "製紙",
          reading: "せいし",
          sentence: "製紙工場を見学した。",
          workUid: "work-bookworm",
        }),
      );
    });
    expect(await screen.findByText("Mined")).toBeTruthy();

    // Unmounting emits LookupEvent + lookup_close
    unmount();
    expect(lookupSpy).toHaveBeenCalledWith(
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

  it("queries Kyaru Connect Host first in prefer_host mode and falls back to Host in auto_fallback mode when local returns 0 entries", async () => {
    const services = createMockServices();
    await services.pairConnectWithUri({
      pairingUri:
        "kyaru://pair?v=1&h=host-dict&n=DictHost&fp=00112233&k=t.s&a=https%3A%2F%2F192.168.1.42%3A19640",
    });
    await services.updateConnectConfig({ dictionaryMode: "prefer_host" });

    const hostSpy = vi.spyOn(services, "lookupConnectHostDictionary");
    const localSpy = vi.spyOn(services, "lookupDictionaryTerms");

    const { unmount } = render(
      <DictionaryPopup
        services={services}
        context={{ query: "図書館" }}
        onClose={vi.fn()}
        recordTelemetry={false}
      />,
    );

    expect(
      await screen.findByText(/Remote definition from Kyaru Connect Host/i),
    ).toBeTruthy();
    expect(hostSpy).toHaveBeenCalledWith("図書館", undefined);
    expect(localSpy).not.toHaveBeenCalled();
    unmount();

    // Switch to auto_fallback and make local return 0 entries -> automatically falls back to Host
    await services.updateConnectConfig({ dictionaryMode: "auto_fallback" });
    hostSpy.mockClear();
    localSpy.mockResolvedValueOnce({
      query: "図書館",
      matchedLength: 0,
      entries: [],
    });

    render(
      <DictionaryPopup
        services={services}
        context={{ query: "図書館" }}
        onClose={vi.fn()}
        recordTelemetry={false}
      />,
    );

    expect(
      await screen.findByText(/Remote definition from Kyaru Connect Host/i),
    ).toBeTruthy();
    expect(localSpy).toHaveBeenCalledTimes(1);
    expect(hostSpy).toHaveBeenCalledWith("図書館", undefined);
  });
});
