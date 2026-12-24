import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createAutoWebServices } from "../services";
import { createMockServices } from "../services/mock";
import type { AppServices } from "../services/types";
import { WatchView } from "./WatchView";

async function openTorrentTab(services: AppServices, onOpenPlayer = vi.fn()) {
  render(<WatchView services={services} onOpenPlayer={onOpenPlayer} />);
  await screen.findByRole("heading", { name: "Watch" });
  fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
  fireEvent.click(await screen.findByRole("button", { name: /^Torrent$/ }));
  return onOpenPlayer;
}

describe("Watch torrent import", () => {
  it("searches Nyaa, inspects a release, and streams the first episode", async () => {
    const services = createMockServices();
    const onOpenPlayer = await openTorrentTab(services);

    fireEvent.change(screen.getByLabelText("Nyaa search"), {
      target: { value: "Frieren" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Search$/ }));

    const selectButtons = await screen.findAllByRole("button", { name: /Select/ });
    fireEvent.click(selectButtons[0]);

    // Videos are checked by default and paired subtitles are flagged.
    await waitFor(() => {
      expect(screen.getAllByText("Subtitles paired").length).toBe(3);
    });
    const checkboxes = screen.getAllByRole("checkbox");
    expect(checkboxes).toHaveLength(4);
    expect(checkboxes.every((c) => (c as HTMLInputElement).checked)).toBe(true);

    // Deselect the last episode, then stream.
    fireEvent.click(checkboxes[3]);
    expect(screen.getByText(/3 selected/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Stream$/ }));

    await waitFor(() => expect(onOpenPlayer).toHaveBeenCalledTimes(1));
    const jobs = await services.listTorrents();
    expect(jobs).toHaveLength(1);
    expect(jobs[0].files.filter((f) => f.kind === "video")).toHaveLength(3);
    expect(jobs[0].mode).toBe("stream");
  });

  it("downloads from a magnet link and manages the job from the Downloads drawer", async () => {
    const services = createMockServices();
    const onOpenPlayer = await openTorrentTab(services);

    fireEvent.click(screen.getByRole("button", { name: /Magnet/ }));
    fireEvent.change(screen.getByLabelText("Magnet link"), {
      target: {
        value: `magnet:?xt=urn:btih:${"ab".repeat(20)}&dn=%5BGroup%5D%20Bocchi`,
      },
    });
    fireEvent.click(screen.getByRole("button", { name: /^Inspect$/ }));
    fireEvent.click(await screen.findByRole("button", { name: /^Download$/ }));

    await screen.findByText(/Added 4 episodes to Downloads/);
    expect(onOpenPlayer).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /^Downloads/ }));
    const drawer = await screen.findByRole("complementary", { name: "Downloads" });
    expect(within(drawer).getByText("Bocchi")).toBeTruthy();

    fireEvent.click(within(drawer).getByRole("button", { name: /Pause/ }));
    await waitFor(() => expect(within(drawer).getByText("Paused")).toBeTruthy());

    fireEvent.click(within(drawer).getByRole("button", { name: /^Remove / }));
    fireEvent.click(within(drawer).getByRole("button", { name: /^Remove$/ }));
    await waitFor(() => expect(within(drawer).getByText("No downloads")).toBeTruthy());
  });

  it("hides torrent controls when the backend does not support them", async () => {
    const services = { ...createMockServices(), torrentsSupported: false };
    render(<WatchView services={services} onOpenPlayer={vi.fn()} />);
    await screen.findByRole("heading", { name: "Watch" });
    expect(screen.queryByRole("button", { name: /^Downloads/ })).toBeNull();
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
    expect(screen.queryByRole("button", { name: /^Torrent$/ })).toBeNull();
  });

  it("exposes torrent controls when createAutoWebServices falls back to mock mode", async () => {
    const services = createAutoWebServices({
      fetchImpl: vi.fn().mockRejectedValue(new Error("offline preview")) as unknown as typeof fetch,
    });
    render(<WatchView services={services} onOpenPlayer={vi.fn()} />);
    await screen.findByRole("heading", { name: "Watch" });
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /^Downloads/ })).toBeTruthy();
    });
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);
    expect(await screen.findByRole("button", { name: /^Torrent$/ })).toBeTruthy();
  });
});
