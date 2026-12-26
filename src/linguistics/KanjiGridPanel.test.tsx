import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useState } from "react";
import { createMockServices } from "../services/mock";
import type { KanjiGridCell, KanjiSortPreset } from "../services/types";
import {
  KANJI_MAX_TILE_PX,
  KANJI_MIN_TILE_PX,
  KANJI_TILE_GAP_PX,
  KanjiGridPanel,
  computeKanjiGridLayout,
} from "./KanjiGridPanel";

interface ResizeObserverRecord {
  target: Element;
  callback: ResizeObserverCallback;
}

let observedTargets: ResizeObserverRecord[] = [];
let mockContainerWidth = 620;

const OriginalResizeObserver = globalThis.ResizeObserver;
const originalClientWidthDescriptor = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  "clientWidth",
);
const originalClientHeightDescriptor = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  "clientHeight",
);
const originalGetBoundingClientRect = HTMLElement.prototype.getBoundingClientRect;

function makeKanjiCells(count: number): KanjiGridCell[] {
  const cells: KanjiGridCell[] = [];
  for (let i = 0; i < count; i++) {
    const ch = String.fromCodePoint(0x4e00 + i);
    cells.push({
      character: ch,
      frequency: Math.max(1, count - i),
      zipfIntensity: (count - i) / count,
      ankiMaturity: i % 3 === 0 ? "mature" : i % 3 === 1 ? "learning" : "none",
      linkedWordsCount: (i % 5) + 1,
      jlptLevel: ((i % 5) + 1) as 1 | 2 | 3 | 4 | 5,
      joyoGrade: ((i % 6) + 1),
      globalRank: i + 1,
    });
  }
  return cells;
}

function parsePx(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : Number.NaN;
}

function parseTranslateY(transform: string): number {
  const match = /translateY\((-?\d+(?:\.\d+)?)px\)/.exec(transform);
  return match ? Number.parseFloat(match[1]) : Number.NaN;
}

function triggerResize(width: number) {
  mockContainerWidth = width;
  act(() => {
    for (const rec of observedTargets) {
      const entry = {
        target: rec.target,
        contentRect: {
          width,
          height: 340,
          top: 0,
          left: 0,
          bottom: 340,
          right: width,
          x: 0,
          y: 0,
          toJSON: () => ({}),
        },
      } as ResizeObserverEntry;
      rec.callback([entry], {} as ResizeObserver);
    }
  });
}

function assertNoRowOverlap(expectedWidth: number) {
  const expected = computeKanjiGridLayout(expectedWidth);
  const rows = screen.getAllByTestId("kanji-virtual-row");
  expect(rows.length).toBeGreaterThanOrEqual(3);

  const rowGeometry = rows
    .map((row) => ({
      el: row,
      index: Number(row.getAttribute("data-row-index")),
      start: parseTranslateY(row.style.transform),
      height: parsePx(row.style.height),
      gridCols: row.style.gridTemplateColumns,
    }))
    .sort((a, b) => a.index - b.index);

  for (let i = 0; i < rowGeometry.length; i++) {
    const row = rowGeometry[i];
    expect(row.height).toBe(expected.tileSize);
    expect(row.gridCols).toBe(`repeat(${expected.columns}, minmax(0, 1fr))`);

    const tiles = within(row.el).getAllByRole("button");
    expect(tiles.length).toBeGreaterThan(0);
    expect(tiles.length).toBeLessThanOrEqual(expected.columns);

    for (const tile of tiles) {
      expect(parsePx(tile.style.height)).toBe(row.height);
      expect(tile.className).not.toContain("aspect-square");
    }

    if (i + 1 < rowGeometry.length) {
      const next = rowGeometry[i + 1];
      if (next.index === row.index + 1) {
        const verticalGap = next.start - (row.start + row.height);
        expect(verticalGap).toBe(KANJI_TILE_GAP_PX);
        expect(verticalGap).toBeGreaterThan(0);
      }
    }
  }
}

function ControlledKanjiGrid({
  cells,
  initialSort,
}: {
  cells: KanjiGridCell[];
  initialSort: KanjiSortPreset;
}) {
  const [sortPreset, setSortPreset] = useState<KanjiSortPreset>(initialSort);
  const services = createMockServices();
  return (
    <KanjiGridPanel
      services={services}
      cells={cells}
      sortPreset={sortPreset}
      onSortChange={setSortPreset}
    />
  );
}

beforeEach(() => {
  observedTargets = [];
  mockContainerWidth = 620;

  globalThis.ResizeObserver = class MockResizeObserver implements ResizeObserver {
    private cb: ResizeObserverCallback;
    constructor(cb: ResizeObserverCallback) {
      this.cb = cb;
    }
    observe(target: Element) {
      observedTargets.push({ target, callback: this.cb });
    }
    unobserve(target: Element) {
      observedTargets = observedTargets.filter((r) => r.target !== target);
    }
    disconnect() {
      observedTargets = observedTargets.filter((r) => r.callback !== this.cb);
    }
  };

  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get: () => mockContainerWidth,
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 340,
  });
  HTMLElement.prototype.getBoundingClientRect = () =>
    ({
      width: mockContainerWidth,
      height: 340,
      top: 0,
      left: 0,
      bottom: 340,
      right: mockContainerWidth,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    }) as DOMRect;
});

afterEach(() => {
  cleanup();
  globalThis.ResizeObserver = OriginalResizeObserver;
  if (originalClientWidthDescriptor) {
    Object.defineProperty(HTMLElement.prototype, "clientWidth", originalClientWidthDescriptor);
  }
  if (originalClientHeightDescriptor) {
    Object.defineProperty(HTMLElement.prototype, "clientHeight", originalClientHeightDescriptor);
  }
  HTMLElement.prototype.getBoundingClientRect = originalGetBoundingClientRect;
});

describe("KanjiGridPanel virtualization and row spacing", () => {
  const widthCases = [
    { name: "zero fallback", width: 0 },
    { name: "narrow", width: 320 },
    { name: "medium", width: 620 },
    { name: "wide desktop", width: 980 },
    { name: "ultrawide", width: 1680 },
    { name: "super ultrawide", width: 2400 },
  ];

  for (const c of widthCases) {
    it(`computes consistent non-overlapping tile and row stride metrics at ${c.name} (${c.width}px)`, () => {
      const layout = computeKanjiGridLayout(c.width);
      expect(layout.columns).toBeGreaterThanOrEqual(1);
      expect(layout.tileSize).toBeGreaterThanOrEqual(KANJI_MIN_TILE_PX);
      expect(layout.tileSize).toBeLessThanOrEqual(KANJI_MAX_TILE_PX);
      expect(layout.gap).toBe(KANJI_TILE_GAP_PX);
      expect(layout.rowStride).toBe(layout.tileSize + layout.gap);
      expect(layout.rowStride - layout.tileSize).toBeGreaterThan(0);

      if (c.width >= 300) {
        const renderedColWidth =
          (c.width - (layout.columns - 1) * layout.gap) / layout.columns;
        // Keep tiles visually square while never overflowing the virtual row height.
        expect(Math.abs(renderedColWidth - layout.tileSize)).toBeLessThanOrEqual(1);
      }
    });
  }

  for (const preset of ["global_frequency", "frequency"] as const) {
    it(`prevents vertical row overlap across narrow, medium, and ultrawide widths in ${preset} mode`, () => {
      const cells = makeKanjiCells(240);
      mockContainerWidth = 340;

      render(<ControlledKanjiGrid cells={cells} initialSort={preset} />);

      // Narrow viewport
      assertNoRowOverlap(340);

      // Resize to medium desktop width
      triggerResize(680);
      assertNoRowOverlap(680);

      // Resize to ultrawide viewport (where hardcoded COLS=10 + aspect-square previously overlapped)
      triggerResize(1520);
      assertNoRowOverlap(1520);

      // Resize back down to narrow viewport
      triggerResize(320);
      assertNoRowOverlap(320);
    });
  }

  it("maintains non-overlapping virtual rows when switching between Global Frequency, JLPT Level, and Corpus Seen", () => {
    const cells = makeKanjiCells(180);
    mockContainerWidth = 1120;

    render(<ControlledKanjiGrid cells={cells} initialSort="global_frequency" />);
    assertNoRowOverlap(1120);

    fireEvent.click(screen.getByRole("button", { name: "JLPT Level" }));
    expect(screen.queryByTestId("kanji-virtual-grid")).toBeNull();
    expect(screen.getByText("N5")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Corpus Seen" }));
    assertNoRowOverlap(1120);

    triggerResize(1600);
    assertNoRowOverlap(1600);
  });
});
