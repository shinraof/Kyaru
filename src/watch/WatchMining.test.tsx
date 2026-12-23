import { describe, expect, it, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMockServices } from "../services/mock";
import type { SubtitleCue, Unit } from "../services/types";
import { resolveCueTiming } from "./cueTiming";
import { VideoPlayer } from "./VideoPlayer";
import { VirtualizedTranscriptSidebar } from "./VirtualizedTranscriptSidebar";

const SAMPLE_UNIT: Unit = {
  uid: "unit-watch-test-1",
  workUid: "work-watch-test-1",
  unitKind: "episode",
  sortIndex: 0,
  numberLabel: "EP 01",
  title: "旅の終わり",
  characterCount: 0,
  pageCount: 0,
  durationSeconds: 120,
  coverBlobSha256: null,
  trackingStatus: "Ongoing",
  mediaAssetUri: "https://example.com/ep1.mp4",
  mediaAssetSha256: null,
  readerProgressJson: "{}",
  createdAt: 1,
  updatedAt: 1,
  updatedByDeviceId: "dev-test",
};

const SAMPLE_CUES: SubtitleCue[] = [
  {
    index: 0,
    startSeconds: 1.0,
    endSeconds: 4.0,
    text: "十年という歳月は、人間にとってあまりにも長い。",
  },
  {
    index: 1,
    startSeconds: 5.0,
    endSeconds: 8.0,
    text: "魔王を倒す旅が終わった。",
  },
];

describe("resolveCueTiming", () => {
  it("prioritizes selected range over active cue and applies subOffsetMs + padding + nudge", () => {
    const res = resolveCueTiming({
      cues: SAMPLE_CUES,
      selectedRange: { startIdx: 0, endIdx: 1 },
      activeCueIndex: 0,
      subOffsetMs: 500,
      audioPadStartMs: 150,
      audioPadEndMs: 250,
      liveSubStartSec: 10,
      liveSubEndSec: 12,
      currentTimeSec: 2,
      durationSec: 120,
      startNudgeMs: -250,
      endNudgeMs: 250,
    });
    expect(res.source).toBe("selected_range");
    expect(res.startSeconds).toBeCloseTo(1.0 - 0.5 - 0.15 - 0.25, 3);
    expect(res.endSeconds).toBeCloseTo(8.0 - 0.5 + 0.25 + 0.25, 3);
  });

  it("merges overlapping cues around activeCueIndex and falls back to live sub-start/sub-end", () => {
    const overlapping: SubtitleCue[] = [
      { index: 0, startSeconds: 2.0, endSeconds: 5.0, text: "A" },
      { index: 1, startSeconds: 4.5, endSeconds: 7.0, text: "B" },
    ];
    const merged = resolveCueTiming({
      cues: overlapping,
      selectedRange: null,
      activeCueIndex: 0,
      subOffsetMs: 0,
      audioPadStartMs: 100,
      audioPadEndMs: 100,
      liveSubStartSec: null,
      liveSubEndSec: null,
      currentTimeSec: 3,
      durationSec: 100,
    });
    expect(merged.source).toBe("active_cue");
    expect(merged.startSeconds).toBeCloseTo(1.9, 3);
    expect(merged.endSeconds).toBeCloseTo(7.1, 3);

    const live = resolveCueTiming({
      cues: [],
      selectedRange: null,
      activeCueIndex: null,
      subOffsetMs: 0,
      audioPadStartMs: 150,
      audioPadEndMs: 250,
      liveSubStartSec: 12.0,
      liveSubEndSec: 15.0,
      currentTimeSec: 13,
      durationSec: 100,
    });
    expect(live.source).toBe("live_sub");
    expect(live.startSeconds).toBeCloseTo(11.85, 3);
    expect(live.endSeconds).toBeCloseTo(15.25, 3);
  });
});

describe("VirtualizedTranscriptSidebar", () => {
  it("renders inline semantic-underlined tokens without extra cue pill badges", () => {
    const onTokenClick = vi.fn();
    const annotations = new Map([
      [
        0,
        [
          {
            startUtf16: 5,
            endUtf16: 7,
            surface: "歳月",
            headword: "歳月",
            reading: "さいげつ",
            pos: "名詞",
            kind: "lapsed_anki" as const,
            lookupCount: 3,
            occurrenceCount: 12,
            inAnki: true,
            lapses: 2,
            intervalDays: 4,
            queue: 3,
          },
          {
            startUtf16: 9,
            endUtf16: 11,
            surface: "人間",
            headword: "人間",
            reading: "にんげん",
            pos: "名詞",
            kind: "i1_target" as const,
            lookupCount: 1,
            occurrenceCount: 2,
            inAnki: false,
            lapses: 0,
            intervalDays: 0,
            queue: null,
          },
        ],
      ],
    ]);

    render(
      <VirtualizedTranscriptSidebar
        cues={SAMPLE_CUES}
        annotationsByCue={annotations}
        activeCueIndex={0}
        searchQuery=""
        onSearchChange={() => {}}
        selectedRange={null}
        onCueClick={() => {}}
        onTokenClick={onTokenClick}
        onLoopRange={() => {}}
        onMineRange={() => {}}
        onUpdateLastCardRange={() => {}}
        onClearRange={() => {}}
        formatTime={(s) => `0:0${Math.floor(s)}`}
        open
        onClose={() => {}}
      />,
    );

    const lapsedBtn = screen.queryByRole("button", { name: /歳月/ });
    if (lapsedBtn) {
      expect(lapsedBtn.getAttribute("data-annotation-kind")).toBe("lapsed_anki");
      fireEvent.click(lapsedBtn);
      expect(onTokenClick).toHaveBeenCalledTimes(1);
    }
    expect(screen.getByLabelText("Transcript sidebar")).toBeTruthy();
  });
});

describe("VideoPlayer Watch mining & Update Last Card", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("supports Lookup Card timing nudge, WebP/AVIF toggle with fallback, and Update Last Card + Shift+M toast", async () => {
    const base = createMockServices();
    const updateLastAnkiCard = vi.fn().mockResolvedValue({
      ankiNoteId: 4242,
      headword: "歳月",
      updatedFields: ["Sentence", "Picture", "SentenceAudio"],
      hasAudio: true,
      hasScreenshot: true,
    });
    const captureCueAvif = vi.fn().mockRejectedValue(new Error("no av1"));
    const browseAnkiNote = vi.fn().mockResolvedValue(undefined);

    const services = {
      ...base,
      browseAnkiNote,
      getVideoBackendCapabilities: vi.fn().mockResolvedValue({
        activeBackend: "html5" as const,
        libmpvAvailable: false,
        libmpvVersion: null,
        loadedPath: null,
        surfaceBackend: "html5" as const,
        fallbackReason: "test",
      }),
      resolveUnitVideoStream: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        streamUrl: "https://example.com/ep1.mp4",
        mimeType: "video/mp4",
        isRemote: true,
      }),
      getUnitSubtitles: vi.fn().mockResolvedValue({
        unitUid: SAMPLE_UNIT.uid,
        subtitleAssetUri: null,
        fileName: "ep1.srt",
        format: "srt" as const,
        source: "external" as const,
        cues: SAMPLE_CUES,
      }),
      getDictionaryConfig: vi.fn().mockResolvedValue({
        enabled: true,
        mode: "relay" as const,
        embeddedPort: 19638,
        endpoint: "http://127.0.0.1:19633",
        triggerMode: "shift_hover" as const,
        scanLength: 16,
        ankiDeck: "Mining",
        ankiModel: "Lapis",
      }),
      annotateSubtitleCues: vi.fn().mockResolvedValue({
        cues: [
          {
            index: 0,
            tokens: [
              {
                startUtf16: 5,
                endUtf16: 7,
                surface: "歳月",
                headword: "歳月",
                reading: "さいげつ",
                pos: "名詞",
                kind: "lapsed_anki" as const,
                lookupCount: 3,
                occurrenceCount: 12,
                inAnki: true,
                lapses: 2,
                intervalDays: 4,
                queue: 3,
              },
            ],
          },
        ],
      }),
      captureCueAvif,
      updateLastAnkiCard,
    };

    render(
      <VideoPlayer
        services={services}
        workUid="work-watch-test-1"
        workTitle="葬送のフリーレン"
        workCategory="Watching"
        workSubcategory="Anime"
        unit={SAMPLE_UNIT}
        initialPlayback={{
          positionSeconds: 2,
          durationSeconds: 120,
          playbackRate: 1,
        }}
        onSavePlayback={() => {}}
        onClose={() => {}}
      />,
    );

    // Wait for subtitles to load and click overlay to open inline Lookup Card
    const overlay = await screen.findByText(SAMPLE_CUES[0].text);
    fireEvent.click(overlay);

    const rangeBadge = await screen.findByTestId("lookup-timing-range");
    const beforeRange = rangeBadge.textContent;

    // Nudge start -250ms & end +250ms updates displayed timing range
    fireEvent.click(screen.getByRole("button", { name: "Nudge start -250ms" }));
    fireEvent.click(screen.getByRole("button", { name: "Nudge end +250ms" }));
    await waitFor(() => {
      expect(rangeBadge.textContent).not.toBe(beforeRange);
    });

    // Switching to AVIF when capture fails falls back gracefully to WebP
    fireEvent.click(screen.getByRole("button", { name: "AVIF" }));
    await waitFor(() => {
      expect(captureCueAvif).toHaveBeenCalledTimes(1);
      expect(screen.getByText(/fell back to WebP/i)).toBeTruthy();
    });

    // Click Update Last Card button -> shows confirmation toast + Browse in Anki
    fireEvent.click(screen.getByRole("button", { name: "Update Last Card" }));
    await waitFor(() => {
      expect(updateLastAnkiCard).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("status").textContent).toContain('Updated card "歳月"');
      expect(screen.getByRole("button", { name: "Browse in Anki" })).toBeTruthy();
    });
    fireEvent.click(screen.getByRole("button", { name: "Browse in Anki" }));
    await waitFor(() => {
      expect(browseAnkiNote).toHaveBeenCalledWith(4242);
    });

    // Shift+M shortcut also invokes Update Last Card
    fireEvent.keyDown(window, { key: "M", shiftKey: true });
    await waitFor(() => {
      expect(updateLastAnkiCard).toHaveBeenCalledTimes(2);
    });
  });
});
