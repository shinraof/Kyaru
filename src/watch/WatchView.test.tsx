import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMockServices } from "../services/mock";
import { WatchView } from "./WatchView";

describe("WatchView (Watch tab & YouTube yt-dlp import)", () => {
  it("inspects and imports a YouTube video via yt-dlp, shows subtitles paired, and opens player", async () => {
    const services = createMockServices();
    const onOpenPlayer = vi.fn();

    render(<WatchView services={services} onOpenPlayer={onOpenPlayer} />);

    // Wait for initial shelf load
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Watch" })).toBeTruthy();
    });

    // Open Import Video modal
    fireEvent.click(screen.getAllByRole("button", { name: /Import Video/i })[0]);

    const urlInput = await screen.findByPlaceholderText(
      /https:\/\/www\.youtube\.com\/watch\?v=/i,
    );
    fireEvent.change(urlInput, {
      target: { value: "https://www.youtube.com/watch?v=dQw4w9WgXcQ" },
    });

    fireEvent.click(screen.getByRole("button", { name: /Inspect/i }));
    await waitFor(() => {
      expect(
        screen.getByText(/Manual Japanese Subtitles/i),
      ).toBeTruthy();
    });

    // Import Stream & Subtitles
    fireEvent.click(
      screen.getByRole("button", { name: /Import Stream & Subtitles/i }),
    );

    await waitFor(() => {
      expect(onOpenPlayer).toHaveBeenCalledTimes(1);
    });

    // Verify show appears on Watch shelf with "subtitles paired" wording
    await waitFor(() => {
      expect(screen.getByText(/1\/1 subtitles paired/i)).toBeTruthy();
    });
  });
});
