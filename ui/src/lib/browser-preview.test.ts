// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { clearMocks } from "@tauri-apps/api/mocks";
import { setupBrowserPreview } from "./browser-preview";
import { viewSchema } from "./player-api";

afterEach(() => { vi.clearAllTimers(); vi.useRealTimers(); clearMocks(); });

it("renders the browser preview through the same semantic player API", async () => {
  vi.useFakeTimers();
  setupBrowserPreview();
  const initial = viewSchema.parse(await invoke<unknown>("player_snapshot"));
  expect(initial.state["media-title"]).toBe("Reel preview");
  const played = viewSchema.parse(await invoke<unknown>("player_action", { action: { type: "toggle_pause" } }));
  expect(played.state.pause).toBe(false);
  expect(played.revision).toBeGreaterThan(initial.revision);
  const styled = viewSchema.parse(await invoke<unknown>("player_action", { action: { type: "set_subtitle_appearance", value: { ...initial.preferences.subtitleAppearance, size: 60 } } }));
  expect(styled.preferences.subtitleAppearance.size).toBe(60);
  const selected = viewSchema.parse(await invoke<unknown>("player_action", { action: { type: "select_queue", index: 1 } }));
  expect(selected.state["media-title"]).toBe("Next in queue");
});
