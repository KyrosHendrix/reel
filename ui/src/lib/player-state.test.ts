import { describe, expect, it } from "vitest";
import {
  clock,
  fileName,
  playerSchema,
  repeats,
  trackName,
} from "./player-state";

describe("player display contract", () => {
  it("handles unavailable display values", () => {
    const state = playerSchema.parse({
      duration: null,
      "track-list": null,
      volume: null,
    });
    expect(state.duration).toBe(0);
    expect(state["track-list"]).toEqual([]);
    expect(state.volume).toBe(100);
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
  it("formats times and tolerates filenames with literal percent signs", () => {
    expect(clock(3661)).toBe("1:01:01");
    expect(clock(-1)).toBe("0:00");
    expect(fileName("C:\\Movies\\100% fun.mkv")).toBe("100% fun.mkv");
    expect(fileName("https://example.com/a%20film.mkv")).toBe("a film.mkv");
  });
});
