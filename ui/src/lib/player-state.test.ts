import { describe, expect, it } from "vitest";
import {
  applyProperty,
  clock,
  fileName,
  playerSchema,
  repeats,
  shouldRemember,
  trackName,
} from "./player-state";

describe("mpv state contract", () => {
  it("handles unavailable properties and unknown future events", () => {
    const state = playerSchema.parse({
      duration: null,
      "track-list": null,
      volume: null,
    });
    expect(state.duration).toBe(0);
    expect(state["track-list"]).toEqual([]);
    expect(state.volume).toBe(100);
    expect(applyProperty(state, "future-property", 3)).toBe(state);
    expect(applyProperty(state, "pause", false).pause).toBe(false);
  });
  it("parses mpv track, chapter, and playlist payloads without dropping identifiers", () => {
    const state = playerSchema.parse({
      "track-list": [
        { id: 2, type: "sub", selected: true, lang: "en", external: true },
      ],
      "chapter-list": [{ time: 12, title: "Opening" }],
      playlist: [{ id: 42, filename: "C:\\film.mkv", current: true }],
    });
    expect(trackName(state["track-list"][0])).toBe("English");
    expect(state.playlist[0].id).toBe(42);
    expect(state["chapter-list"][0].time).toBe(12);
  });
  it.each([
    ["no", false],
    [false, false],
    [0, false],
    ["inf", true],
    [true, true],
    [2, true],
  ])("interprets repeat value %s", (value, expected) => {
    expect(repeats(value)).toBe(expected);
  });
  it.each([
    [600, 3600, true],
    [4, 3600, false],
    [3595, 3600, false],
    [30, 60, false],
    [0, 0, false],
    [10, 120, true],
    [110, 120, true],
  ])(
    "preserves the Rust resume rule at %s/%s",
    (position, duration, expected) => {
      expect(
        shouldRemember(playerSchema.parse({ "time-pos": position, duration })),
      ).toBe(expected);
    },
  );
  it("formats times and tolerates filenames with literal percent signs", () => {
    expect(clock(3661)).toBe("1:01:01");
    expect(clock(-1)).toBe("0:00");
    expect(fileName("C:\\Movies\\100% fun.mkv")).toBe("100% fun.mkv");
    expect(fileName("https://example.com/a%20film.mkv")).toBe("a film.mkv");
  });
});
