import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { JimakuSettingsPanel } from "../settings/JimakuSettingsPanel";
import {
  extractEpisodeNumberFromLabel,
  JimakuSearchModal,
} from "./JimakuSearchModal";

describe("Jimaku integration", () => {
  beforeEach(async () => {
    const services = createMockServices();
    await services.saveJimakuConfig({ clearApiKey: true });
  });

  it("extracts episode numbers from common labels", () => {
    expect(extractEpisodeNumberFromLabel("S01E04")).toBe(4);
    expect(extractEpisodeNumberFromLabel("Ep. 12")).toBe(12);
    expect(extractEpisodeNumberFromLabel("第3話")).toBe(3);
    expect(extractEpisodeNumberFromLabel("07")).toBe(7);
    expect(extractEpisodeNumberFromLabel("Movie")).toBeNull();
  });

  it("saves, masks, tests, and removes the user-provided Jimaku API key in Settings", async () => {
    const services = createMockServices();
    const openExternalUrl = vi
      .spyOn(services, "openExternalUrl")
      .mockResolvedValue(undefined);
    render(<JimakuSettingsPanel services={services} />);

    await screen.findByText(/No Jimaku API key saved yet/i);

    fireEvent.click(screen.getByRole("link", { name: /Get API Key/i }));
    expect(openExternalUrl).toHaveBeenCalledWith("https://jimaku.cc/account");

    const input = screen.getByLabelText(/Jimaku API Key/i) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "jmk_user_secret_9876" } });
    fireEvent.click(screen.getByRole("button", { name: /Save API Key/i }));

    await screen.findByText(/API key saved/i);
    expect(screen.getByText("••••9876")).toBeTruthy();
    expect(input.value).toBe("");
    expect(screen.queryByText(/jmk_user_secret_9876/)).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Test Connection/i }));
    await screen.findByText(/Connected to Jimaku API successfully/i);

    fireEvent.click(screen.getByRole("button", { name: /Remove Key/i }));
    fireEvent.click(screen.getByRole("button", { name: /Confirm Remove/i }));
    await screen.findByText(/No Jimaku API key saved yet/i);
  });

  it("prompts for user Jimaku API key inline, searches entries, and attaches subtitles", async () => {
    const services = createMockServices();
    const openExternalUrl = vi
      .spyOn(services, "openExternalUrl")
      .mockResolvedValue(undefined);
    const onAttached = vi.fn();
    const onClose = vi.fn();

    render(
      <JimakuSearchModal
        services={services}
        unitUid="unit-test-1"
        workTitle="Frieren"
        unitLabel="S01E04"
        onAttached={onAttached}
        onClose={onClose}
      />,
    );

    await screen.findByText(/Connect Your Jimaku API Key/i);
    fireEvent.click(screen.getByRole("link", { name: /jimaku\.cc\/account/i }));
    expect(openExternalUrl).toHaveBeenCalledWith("https://jimaku.cc/account");
    const keyInput = screen.getByLabelText("Jimaku API Key");
    fireEvent.change(keyInput, { target: { value: "jmk_inline_key_1234" } });
    fireEvent.click(screen.getByRole("button", { name: /Save & Continue/i }));

    // Automatically searches using prefilled show title once key is saved
    await screen.findByText("葬送のフリーレン");
    fireEvent.click(screen.getByText("葬送のフリーレン"));

    await screen.findByText("Episode_04_WEBRip.ja.ass");
    fireEvent.click(screen.getByRole("button", { name: /^Attach$/i }));

    await waitFor(() => {
      expect(onAttached).toHaveBeenCalledTimes(1);
    });
    expect(onAttached.mock.calls[0][0].fileName).toBe("Episode_04_WEBRip.ja.ass");
    expect(onAttached.mock.calls[0][0].source).toBe("jimaku");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("inspects a ZIP subtitle pack and attaches a chosen episode file inside it", async () => {
    const services = createMockServices();
    await services.saveJimakuConfig({ apiKey: "jmk_zip_test_5555" });
    const onAttached = vi.fn();

    render(
      <JimakuSearchModal
        services={services}
        unitUid="unit-test-zip"
        workTitle="Frieren"
        unitLabel="Ep. 1"
        onAttached={onAttached}
        onClose={() => {}}
      />,
    );

    await screen.findByText("葬送のフリーレン");
    fireEvent.click(screen.getByText("葬送のフリーレン"));

    await screen.findByText("Season_01_Complete.ja.zip");
    fireEvent.click(screen.getByRole("button", { name: /Open Pack/i }));

    await screen.findByText("Ep02.ja.srt");
    const attachButtons = screen.getAllByRole("button", { name: /^Attach$/i });
    fireEvent.click(attachButtons[1]);

    await waitFor(() => {
      expect(onAttached).toHaveBeenCalledTimes(1);
    });
    expect(onAttached.mock.calls[0][0].fileName).toBe("Ep02.ja.srt");
  });
});
