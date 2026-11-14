// @vitest-environment jsdom
import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { defaultSubtitleAppearance } from "@/lib/subtitle-appearance";
import { initialView, viewSchema } from "@/lib/player-api";

const native = vi.hoisted(() => ({
  invoke: vi.fn<(name: string, args?: unknown) => Promise<unknown>>(),
  listeners: new Map<string, Set<(event: { payload: unknown }) => void>>(),
  window: {
    setTitle: vi.fn(async () => {}), setFullscreen: vi.fn(async () => {}),
    setAlwaysOnTop: vi.fn(async () => {}), isMaximized: vi.fn(async () => false),
    setSize: vi.fn(async () => {}), startDragging: vi.fn(async () => {}),
    minimize: vi.fn(async () => {}), toggleMaximize: vi.fn(async () => {}), close: vi.fn(async () => {}),
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: native.invoke }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => native.window }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    const handlers = native.listeners.get(name) ?? new Set();
    handlers.add(handler); native.listeners.set(name, handlers);
    return () => handlers.delete(handler);
  },
}));

let view = structuredClone(initialView);
function emit(name: string, payload: unknown): void {
  act(() => native.listeners.get(name)?.forEach((handler) => handler({ payload })));
}
function property(name: string, data: unknown): void {
  view = viewSchema.parse({ ...view, revision: view.revision + 1, state: { ...view.state, [name]: data } });
  emit("player-state", view);
}

beforeEach(() => {
  vi.clearAllMocks(); native.listeners.clear(); localStorage.clear();
  view = viewSchema.parse({
    revision: 1,
    preferences: initialView.preferences,
    state: {
      path: "C:\\film.mkv", "media-title": "Test film", duration: 3600, "time-pos": 600,
      pause: true, "idle-active": false, "track-list": [{ id: 1, type: "video" }],
      playlist: [{ id: 5, filename: "C:\\film.mkv", current: true }],
    },
  });
  native.invoke.mockImplementation(async () => structuredClone(view));
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("React presentation with the Rust player boundary", () => {
  it("hydrates, sends semantic playback actions, and reflects native state", async () => {
    render(<App />); await screen.findByText("Test film");
    await userEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "toggle_pause" } });
    property("pause", false);
    expect(screen.getByRole("button", { name: "Pause" })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: "j" });
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "seek_by", delta: -10 } });
    fireEvent.keyDown(document.body, { key: "f" });
    await waitFor(() => expect(native.window.setFullscreen).toHaveBeenCalledWith(true));
    property("media-title", "New film"); expect(screen.getByText("New film")).toBeTruthy();
  });
  it("opens the native picker and sends queue actions", async () => {
    render(<App />); await screen.findByText("Test film");
    fireEvent.keyDown(document.body, { key: "o", ctrlKey: true });
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "open_files", append: false, subtitles: false } });
    await userEvent.click(screen.getByRole("button", { name: "Queue" }));
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "open_files", append: true, subtitles: false } });
    await userEvent.click(screen.getByRole("button", { name: /Remove film.mkv/ }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "remove_queue", index: 0 } });
  });
  it("keeps menu and dialog keyboard handling intact", async () => {
    render(<App />); await screen.findByText("Test film");
    await userEvent.click(screen.getByRole("button", { name: "Playback speed" }));
    await userEvent.click(screen.getByRole("menuitemradio", { name: "1.5×" }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_speed", value: 1.5 } });
    fireEvent.keyDown(document.body, { key: "?" });
    const dialog = await screen.findByRole("dialog");
    const count = native.invoke.mock.calls.length;
    fireEvent.keyDown(dialog, { key: "j" }); expect(native.invoke.mock.calls.length).toBe(count);
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
  it("passes existing browser preferences to Rust and cleans StrictMode listeners", async () => {
    localStorage.setItem("volume", "0"); localStorage.setItem("remaining", "1");
    localStorage.setItem("subtitle-appearance", JSON.stringify(defaultSubtitleAppearance));
    const rendered = render(<StrictMode><App /></StrictMode>);
    await screen.findByText("Test film");
    expect(native.invoke).toHaveBeenCalledWith("player_snapshot", { legacyPreferences: {
      volume: "0", remaining: "1", subtitleAppearance: JSON.stringify(defaultSubtitleAppearance),
    } });
    expect(native.listeners.get("player-state")?.size).toBe(1);
    expect(native.listeners.get("player-notice")?.size).toBe(1);
    rendered.unmount();
    expect([...native.listeners.values()].every((handlers) => handlers.size === 0)).toBe(true);
  });
  it("routes native drops and displays native playback errors", async () => {
    render(<App />); await screen.findByText("Test film");
    emit("tauri://drag-enter", {}); expect(screen.getByText("Drop to play")).toBeTruthy();
    emit("tauri://drag-drop", { paths: ["C:\\dropped.mkv"], position: { x: 0, y: 0 } });
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "open_paths", paths: ["C:\\dropped.mkv"], append: false } });
    emit("player-notice", "This file cannot be played");
    expect(screen.getByRole("status").textContent).toBe("This file cannot be played");
  });
  it("preserves slider accessibility and keeps arrow keys out of global seeking", async () => {
    render(<App />); await screen.findByText("Test film");
    const volume = screen.getByRole("slider", { name: "Volume" });
    expect(screen.getByRole("slider", { name: "Seek" }).getAttribute("aria-valuetext")).toBe("10:00 of 1:00:00");
    volume.focus(); fireEvent.keyDown(volume, { key: "ArrowLeft" });
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_volume", value: 99 } });
    expect(native.invoke).not.toHaveBeenCalledWith("player_action", { action: { type: "seek_by", delta: -5 } });
  });
  it("keeps newer events when the initial snapshot arrives late", async () => {
    let finish: ((value: unknown) => void) | undefined;
    native.invoke.mockImplementation(async (name) => name === "player_snapshot" ? new Promise((resolve) => { finish = resolve; }) : structuredClone(view));
    render(<App />); await waitFor(() => expect(finish).toBeDefined());
    const stale = structuredClone(view);
    property("media-title", "Newest title");
    await act(async () => finish?.(stale));
    expect(screen.getByText("Newest title")).toBeTruthy(); expect(screen.queryByText("Test film")).toBeNull();
  });
  it("ignores stale action responses and malformed events", async () => {
    render(<App />); await screen.findByText("Test film");
    const stale = structuredClone(view); property("media-title", "Newest title");
    emit("player-state", stale); emit("player-state", { invalid: true });
    expect(screen.getByText("Newest title")).toBeTruthy();
  });
  it("does not resend subtitle layout commands for unrelated full-state updates", async () => {
    render(<App />); await screen.findByText("Test film");
    await waitFor(() => expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_subtitle_margin", value: 36 } }));
    const before = native.invoke.mock.calls.filter(([, args]) => JSON.stringify(args).includes("set_subtitle_margin")).length;
    property("time-pos", 601);
    await act(async () => {});
    expect(native.invoke.mock.calls.filter(([, args]) => JSON.stringify(args).includes("set_subtitle_margin")).length).toBe(before);
  });
  it("shows native subtitle preferences and sends edits through the same dialog", async () => {
    view.preferences.subtitleAppearance.size = 60;
    render(<App />); await screen.findByText("Test film");
    await userEvent.click(screen.getByRole("button", { name: "Subtitles and audio" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Appearance…" }));
    const dialog = await screen.findByRole("dialog", { name: "Subtitle appearance" });
    const size = screen.getByRole("slider", { name: "Text size" });
    expect(size.getAttribute("aria-valuenow")).toBe("60");
    size.focus(); fireEvent.keyDown(size, { key: "End" });
    await waitFor(() => expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_subtitle_appearance", value: { ...defaultSubtitleAppearance, size: 72 } } }));
    const count = native.invoke.mock.calls.length; fireEvent.keyDown(dialog, { key: "j" }); expect(native.invoke.mock.calls.length).toBe(count);
    await userEvent.click(screen.getByRole("button", { name: "Reset to defaults" }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_subtitle_appearance", value: defaultSubtitleAppearance } });
  });
  it("reports command failures and keeps preferences owned by Rust", async () => {
    render(<App />); await screen.findByText("Test film");
    native.invoke.mockRejectedValueOnce(new Error("rejected"));
    await userEvent.click(screen.getByRole("button", { name: "Play" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Playback command failed"));
    expect(localStorage.length).toBe(0);
  });
  it("keeps rapid subtitle edits visible while Rust is still applying earlier edits", async () => {
    render(<App />); await screen.findByText("Test film");
    await userEvent.click(screen.getByRole("button", { name: "Subtitles and audio" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Appearance…" }));
    const pending: ((value: unknown) => void)[] = [];
    native.invoke.mockImplementation(async (name, args) => {
      if (name === "player_action" && JSON.stringify(args).includes("set_subtitle_appearance"))
        return new Promise((resolve) => pending.push(resolve));
      return structuredClone(view);
    });
    const size = screen.getByRole("slider", { name: "Text size" });
    size.focus(); fireEvent.keyDown(size, { key: "End" });
    const outline = screen.getByRole("slider", { name: "Outline thickness" });
    outline.focus(); fireEvent.keyDown(outline, { key: "End" });
    expect(size.getAttribute("aria-valuenow")).toBe("72");
    expect(outline.getAttribute("aria-valuenow")).toBe("6");
    await waitFor(() => expect(pending.length).toBe(1));
    property("time-pos", 602);
    expect(size.getAttribute("aria-valuenow")).toBe("72");
    await act(async () => pending[0](structuredClone(view)));
    await waitFor(() => expect(pending.length).toBe(2));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "set_subtitle_appearance", value: { ...defaultSubtitleAppearance, size: 72, outlineSize: 6 } } });
    await act(async () => pending[1](structuredClone(view)));
  });
  it("uses the native remaining-time preference", async () => {
    view.preferences.remaining = true;
    render(<App />); await screen.findByText("Test film");
    expect(screen.getByRole("button", { name: "Toggle remaining time" }).textContent).toBe("-50:00");
    await userEvent.click(screen.getByRole("button", { name: "Toggle remaining time" }));
    expect(native.invoke).toHaveBeenCalledWith("player_action", { action: { type: "toggle_remaining" } });
  });
});
