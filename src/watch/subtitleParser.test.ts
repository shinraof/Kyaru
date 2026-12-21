import { describe, expect, it } from "vitest";
import { parseSubtitleText } from "./subtitleParser";

describe("parseSubtitleText", () => {
  it("parses SRT, deduplicates YouTube rolling VTT overlaps, and strips ASS override tags", () => {
    const srt =
      "1\n00:00:01,000 --> 00:00:04,500\n十年という歳月は長い。\n\n2\n00:00:05,000 --> 00:00:08,000\n冒険の終わり。\n";
    const srtCues = parseSubtitleText(srt, "srt");
    expect(srtCues).toHaveLength(2);
    expect(srtCues[0].text).toBe("十年という歳月は長い。");
    expect(srtCues[0].startSeconds).toBeCloseTo(1.0, 2);

    const ytVtt =
      "WEBVTT\nKind: captions\nLanguage: ja\n\n00:00:01.000 --> 00:00:03.000\n<c>これは</c><00:00:01.500><c>テストです</c>\n\n00:00:03.000 --> 00:00:05.000\nこれはテストです\n次の行が始まる\n";
    const vttCues = parseSubtitleText(ytVtt, "vtt");
    expect(vttCues).toHaveLength(2);
    expect(vttCues[0].text).toBe("これはテストです");
    expect(vttCues[1].text).toBe("次の行が始まる");

    const ass =
      "[Events]\nDialogue: 0,0:00:02.10,0:00:06.25,Default,,0,0,0,,{\\an8}手加減なしで\\N稽古をつける。\n";
    const assCues = parseSubtitleText(ass, "ass");
    expect(assCues).toHaveLength(1);
    expect(assCues[0].text).toBe("手加減なしで 稽古をつける。");
  });
});
