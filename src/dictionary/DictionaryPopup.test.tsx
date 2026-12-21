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
});
