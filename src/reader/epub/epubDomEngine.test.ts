import { describe, expect, it } from "vitest";
import {
  applyHighlightsToContainer,
  buildEpubSentenceEvents,
  clearHighlightMarks,
  countHoshiChars,
  extractSelectionContext,
  extractSentencesInCharRange,
  extractTextSliceInRange,
  findDomPointForCharOffset,
  findRangeForCharSpan,
  indexContainerTextOffsets,
} from "./epubDomEngine";

describe("epubDomEngine", () => {
  it("excludes <rt>/<rp>, <script>, and U+3000 whitespace from character offsets", () => {
    const container = document.createElement("div");
    container.innerHTML = `
      <p id="p1">${"\u3000"}<ruby>植物紙<rt>しょくぶつし</rt></ruby>を作る。</p>
      <p id="p2">「<ruby>洗礼式<rp>(</rp><rt>せんれいしき</rt><rp>)</rp></ruby>だ！」</p>
      <script>ignoredContent()</script>
    `;

    const { spans, totalChars } = indexContainerTextOffsets(container);
    // 植物紙(3) + を作る。(4) + 「(1) + 洗礼式(3) + だ！」(3) = 14
    expect(totalChars).toBe(14);
    expect(countHoshiChars("\u3000植物紙を作る。「洗礼式だ！」")).toBe(14);

    const pt = findDomPointForCharOffset(spans, 8);
    expect(pt).not.toBeNull();
    expect(pt?.node.data.slice(pt.offset, pt.offset + 1)).toBe("洗");
  });

  it("extracts selection text, bracket furigana, and Japanese sentence context", () => {
    const container = document.createElement("div");
    container.innerHTML = `
      <p>今日は寒い。<ruby>植物紙<rt>しょくぶつし</rt></ruby>の材料を集めた！明日は休む。</p>
    `;
    document.body.appendChild(container);
    try {
      const { spans } = indexContainerTextOffsets(container);
      // Skip "今日は寒い。"(6), select "植物紙"(3)
      const range = findRangeForCharSpan(document, spans, 6, 3);
      expect(range).not.toBeNull();
      const ctx = extractSelectionContext(container, range!, spans);
      expect(ctx).not.toBeNull();
      expect(ctx?.chapterStartOffset).toBe(6);
      expect(ctx?.charLength).toBe(3);
      expect(ctx?.text).toBe("植物紙");
      expect(ctx?.textFurigana).toBe("植物紙[しょくぶつし]");
      expect(ctx?.sentenceContext).toBe("植物紙の材料を集めた！");
    } finally {
      container.remove();
    }
  });

  it("applies and clears multiple Hoshi highlight marks cleanly without mutating character totals", () => {
    const container = document.createElement("div");
    container.innerHTML = `<p><ruby>植物紙<rt>しょくぶつし</rt></ruby>と<ruby>洗礼式<rt>せんれいしき</rt></ruby>の日。</p>`;

    const before = indexContainerTextOffsets(container).totalChars;
    // Total chapter chars: 植物紙(3) + と(1) + 洗礼式(3) + の日。(3) = 10
    expect(before).toBe(10);

    const applied = applyHighlightsToContainer(
      container,
      [
        {
          id: "hl-1",
          character: 100,
          offset: 3,
          text: "植物紙",
          color: "yellow",
          createdAt: 1,
        },
        {
          id: "hl-2",
          character: 104,
          offset: 3,
          text: "洗礼式",
          color: "purple",
          createdAt: 2,
        },
      ],
      100,
      before,
    );

    expect(applied).toBe(2);
    const marks = container.querySelectorAll("mark.kyaru-hoshi-hl");
    expect(marks).toHaveLength(2);
    expect(marks[0].textContent).toBe("植物紙");
    expect(marks[0].getAttribute("data-hl-color")).toBe("yellow");
    expect(marks[1].textContent).toBe("洗礼式");
    expect(marks[1].getAttribute("data-hl-color")).toBe("purple");

    // Highlighted marks must keep character offsets identical
    const after = indexContainerTextOffsets(container).totalChars;
    expect(after).toBe(before);

    const slice = extractTextSliceInRange(
      indexContainerTextOffsets(container).spans,
      0,
      4,
    );
    expect(slice).toBe("植物紙と");

    clearHighlightMarks(container);
    expect(container.querySelectorAll("mark.kyaru-hoshi-hl")).toHaveLength(0);
    expect(indexContainerTextOffsets(container).totalChars).toBe(before);
  });

  it("splits Japanese sentences across blocks, <br>, ruby, and quoted terminators", () => {
    const container = document.createElement("div");
    container.innerHTML = `
      <h2>第一章</h2>
      <p>${"\u3000"}<ruby>植物紙<rt>しょくぶつし</rt></ruby>を作る。次の作業だ！<br/>「本当にいいの！？」</p>
      <p>静かにうなずいた</p>
    `;
    document.body.appendChild(container);
    try {
      const { spans, totalChars } = indexContainerTextOffsets(container);

      const all = extractSentencesInCharRange(container, spans, 0, totalChars);
      expect(all.map((s) => s.text)).toEqual([
        "第一章",
        "植物紙を作る。",
        "次の作業だ！",
        "「本当にいいの！？」",
        "静かにうなずいた",
      ]);
      expect(all.every((s) => s.complete)).toBe(true);
      expect(all[0].chapterStartOffset).toBe(0);
      expect(all[1].chapterStartOffset).toBe(3); // 第一章(3)
      expect(all[2].chapterStartOffset).toBe(10); // 第一章(3) + 植物紙を作る。(7)
      expect(all[3].chapterStartOffset).toBe(16); // + 次の作業だ！(6)
      expect(all[4].chapterStartOffset).toBe(26); // + 「本当にいいの！？」(10)

      // Mid-chapter incomplete trailing clause must be marked incomplete
      const midSlice = extractSentencesInCharRange(container, spans, 0, 14);
      expect(midSlice).toHaveLength(3);
      expect(midSlice[1].complete).toBe(true);
      expect(midSlice[2]).toMatchObject({
        text: "次の作業",
        chapterStartOffset: 10,
        charLength: 4,
        complete: false,
      });

      // Slicing right between terminator "？" and closing quote "」" stays incomplete
      const splitQuote = extractSentencesInCharRange(container, spans, 16, 25);
      expect(splitQuote).toEqual([
        {
          text: "「本当にいいの！？",
          chapterStartOffset: 16,
          charLength: 9,
          complete: false,
        },
      ]);

      // Selection context sentenceStartOffset matches automatic sentence slice offset
      const range = findRangeForCharSpan(document, spans, 11, 2); // "の作" inside "次の作業だ！"
      expect(range).not.toBeNull();
      const ctx = extractSelectionContext(container, range!, spans);
      expect(ctx?.sentenceContext).toBe("次の作業だ！");
      expect(ctx?.sentenceStartOffset).toBe(all[2].chapterStartOffset);
    } finally {
      container.remove();
    }
  });

  it("builds deterministic kyaru:epub events with monotonic timestamps and first-event page credit", () => {
    const events = buildEpubSentenceEvents({
      workUid: "work-bookworm",
      unitUid: "unit-bw-3",
      category: "Reading",
      subcategory: "Light Novel",
      chapterIndex: 2,
      slices: [
        { text: "植物紙を作る。", chapterStartOffset: 10, charLength: 7, complete: true },
        { text: "洗礼式まで時間がない。", chapterStartOffset: 17, charLength: 11, complete: true },
        { text: "急ごう！", chapterStartOffset: 28, charLength: 4, complete: true },
      ],
      spanStartMs: 1_000,
      spanEndMs: 23_000,
      pagesDelta: 2,
    });

    expect(events).toHaveLength(3);
    expect(events.map((e) => e.source)).toEqual([
      "kyaru:epub",
      "kyaru:epub",
      "kyaru:epub",
    ]);
    expect(events.map((e) => e.externalLineId)).toEqual([
      "unit-bw-3:ch2:10",
      "unit-bw-3:ch2:17",
      "unit-bw-3:ch2:28",
    ]);
    expect(events.map((e) => e.pagesDelta)).toEqual([2, 0, 0]);
    expect(events[0].timestampMs).toBe(1_000);
    expect(events[1].timestampMs!).toBeGreaterThan(events[0].timestampMs!);
    expect(events[2].timestampMs!).toBeGreaterThan(events[1].timestampMs!);
    expect(events[2].timestampMs!).toBeLessThanOrEqual(23_000);
  });
});
