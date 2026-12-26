import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { encodeQrCode, QrCodeSvg } from "./QrCodeSvg";

afterEach(() => {
  cleanup();
});

function assertValidFinderPattern(
  modules: boolean[][],
  top: number,
  left: number,
) {
  for (let dr = 0; dr < 7; dr++) {
    for (let dc = 0; dc < 7; dc++) {
      const dist = Math.max(Math.abs(dr - 3), Math.abs(dc - 3));
      const expectedDark = dist !== 2;
      expect(modules[top + dr][left + dc]).toBe(expectedDark);
    }
  }
}

describe("QrCodeSvg (Pure-TS ISO/IEC 18004 QR encoder)", () => {
  it("encodes short payloads into Version 1 with valid finders, timing patterns, and dark module", () => {
    const res = encodeQrCode("kyaru://pair", "M");
    expect(res.version).toBe(1);
    expect(res.size).toBe(21);
    expect(res.modules.length).toBe(21);
    expect(res.modules.every((row) => row.length === 21)).toBe(true);

    // Three 7x7 finder patterns
    assertValidFinderPattern(res.modules, 0, 0);
    assertValidFinderPattern(res.modules, 0, res.size - 7);
    assertValidFinderPattern(res.modules, res.size - 7, 0);

    // Timing patterns on row 6 and col 6
    for (let i = 8; i < res.size - 8; i++) {
      expect(res.modules[6][i]).toBe(i % 2 === 0);
      expect(res.modules[i][6]).toBe(i % 2 === 0);
    }

    // Mandatory dark module at (size - 8, 8)
    expect(res.modules[res.size - 8][8]).toBe(true);
  });

  it("encodes realistic multi-address kyaru://pair URIs cleanly across higher versions (v7-v16)", () => {
    const longUri =
      "kyaru://pair?v=1&h=host-desktop-0123456789abcdef&n=Meiya%20Linux%20Desktop" +
      "&fp=a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aabbccddeeff00" +
      "&k=tkt_9876543210.AbCdEfGhIjKlMnOpQrStUvWxYz012345" +
      "&a=https%3A%2F%2F192.168.1.42%3A19640" +
      "&a=https%3A%2F%2F100.64.0.10%3A19640" +
      "&a=https%3A%2F%2Fkyaru.example.com";

    const res = encodeQrCode(longUri, "M");
    expect(res.version).toBeGreaterThanOrEqual(7);
    expect(res.version).toBeLessThanOrEqual(16);
    expect(res.size).toBe(17 + 4 * res.version);

    assertValidFinderPattern(res.modules, 0, 0);
    assertValidFinderPattern(res.modules, 0, res.size - 7);
    assertValidFinderPattern(res.modules, res.size - 7, 0);
    expect(res.modules[res.size - 8][8]).toBe(true);

    // Verify reasonable dark/light density (sanity check against blank/all-black matrices)
    let dark = 0;
    for (const row of res.modules) {
      for (const cell of row) if (cell) dark++;
    }
    const ratio = dark / (res.size * res.size);
    expect(ratio).toBeGreaterThan(0.25);
    expect(ratio).toBeLessThan(0.75);
  });

  it("renders a crisp SVG with quiet zone for a kyaru://pair URI", () => {
    const uri =
      "kyaru://pair?v=1&h=host-1&n=Kyaru&fp=0123456789abcdef&k=t1.secret&a=https%3A%2F%2F192.168.1.20%3A19640";
    render(<QrCodeSvg value={uri} size={180} quietZone={4} />);

    const svg = screen.getByRole("img", { name: /Pairing QR code/i });
    expect(svg.tagName.toLowerCase()).toBe("svg");
    expect(svg.getAttribute("shape-rendering")).toBe("crispEdges");
    const matrixSize = Number(svg.getAttribute("data-qr-size"));
    expect(matrixSize).toBeGreaterThanOrEqual(21);
    expect(svg.getAttribute("viewBox")).toBe(
      `0 0 ${matrixSize + 8} ${matrixSize + 8}`,
    );
    const path = svg.querySelector("path");
    expect(path?.getAttribute("d")?.length).toBeGreaterThan(20);
  });
});
