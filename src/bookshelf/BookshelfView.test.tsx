import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockServices } from "../services/mock";
import { BookshelfView } from "./BookshelfView";

afterEach(() => {
  cleanup();
  try {
    localStorage.clear();
  } catch {
    // ignore
  }
});

describe("BookshelfView", () => {
  it("lists only bound active Reading works without telemetry stats, drills into Volumes, opens Reader, and launches EPUB import", async () => {
    const services = createMockServices();
    const onTitleChange = vi.fn();
    const onOpenReader = vi.fn();

    render(
      <BookshelfView
        services={services}
        onTitleChange={onTitleChange}
        onOpenReader={onOpenReader}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
      expect(screen.getByText("よつばと!")).toBeTruthy();
    });

    // Non-Reading works never appear on the Reading bookshelf
    expect(screen.queryByText("葬送のフリーレン")).toBeNull();
    expect(screen.queryByText("ゆる言語学ラジオ")).toBeNull();
    expect(screen.queryByText("STEINS;GATE")).toBeNull();
    expect(screen.queryByText("ペルソナ5 ザ・ロイヤル")).toBeNull();

    // Shelf root stays 100% stat-free and sets Hyprland-safe title
    expect(onTitleChange).toHaveBeenCalledWith("Bookshelf");
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
    expect(screen.queryByRole("button", { name: /Log Session/i })).toBeNull();

    // Format filter isolates Manga vs Novels
    fireEvent.click(screen.getByRole("button", { name: "Manga" }));
    await waitFor(() => {
      expect(screen.queryByText("本好きの下剋上")).toBeNull();
      expect(screen.getByText("よつばと!")).toBeTruthy();
    });
    // Two "All" buttons exist (format + bookmark filters); click format group's "All"
    const formatAll = screen
      .getByRole("group", { name: "Format filter" })
      .querySelector("button")!;
    fireEvent.click(formatAll);
    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
    });

    // Open multi-volume series view
    fireEvent.click(screen.getByText("本好きの下剋上"));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Volumes" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Relink Folder" })).toBeTruthy();
      expect(screen.getAllByRole("button", { name: "Bind File" }).length).toBeGreaterThan(0);
    });
    expect(onTitleChange).toHaveBeenCalledWith("本好きの下剋上");
    expect(document.body.textContent).not.toMatch(/\b(chars|cph|pph|lookup)\b/i);
    expect(screen.queryByRole("button", { name: /Log Session/i })).toBeNull();

    // Launching Read calls onOpenReader with bound unit
    const readBtns = screen
      .getAllByRole("button", { name: /^Read/i })
      .filter((btn) => !(btn as HTMLButtonElement).disabled);
    fireEvent.click(readBtns[0]);
    expect(onOpenReader).toHaveBeenCalledTimes(1);
    expect(onOpenReader).toHaveBeenCalledWith("work-bookworm", expect.any(String));

    // Import EPUB modal opens from the series header
    fireEvent.click(screen.getByRole("button", { name: "Import EPUB" }));
    await waitFor(() => {
      expect(screen.getByText(/Import EPUB/i)).toBeTruthy();
    });
  });

  it("opens Import EPUB modal from the bookshelf toolbar", async () => {
    const services = createMockServices();
    render(
      <BookshelfView
        services={services}
        onTitleChange={vi.fn()}
        onOpenReader={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText("本好きの下剋上")).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "Import" }));
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: /Import EPUB/i })).toBeTruthy();
    });
  });
});
