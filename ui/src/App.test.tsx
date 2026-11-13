// @vitest-environment jsdom
import { StrictMode } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import {
  defaultSubtitleAppearance,
  subtitleAppearanceKey,
  subtitleProperties,
} from "@/lib/subtitle-appearance";

const native = vi.hoisted(() => ({
  invoke:
    vi.fn<(name: string, args?: { command: unknown[] }) => Promise<unknown>>(),
  open: vi.fn<() => Promise<string[] | null>>(),
  listeners: new Map<string, Set<(event: { payload: unknown }) => void>>(),
  window: {
    setTitle: vi.fn(async () => {}),
    setFullscreen: vi.fn(async () => {}),
    setAlwaysOnTop: vi.fn(async () => {}),
    isMaximized: vi.fn(async () => false),
    setSize: vi.fn(async () => {}),
    startDragging: vi.fn(async () => {}),
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    close: vi.fn(async () => {}),
  },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: native.invoke }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => native.window,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: native.open }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (
    name: string,
    handler: (event: { payload: unknown }) => void,
  ) => {
    const handlers = native.listeners.get(name) ?? new Set();
    handlers.add(handler);
    native.listeners.set(name, handlers);
    return () => handlers.delete(handler);
  },
}));

function emit(name: string, payload: unknown): void {
  act(() => {
    native.listeners.get(name)?.forEach((handler) => handler({ payload }));
  });
}
function property(name: string, data: unknown): void {
  emit("mpv", { event: "property-change", name, data });
}

beforeEach(() => {
  vi.clearAllMocks();
  native.listeners.clear();
  localStorage.clear();
  native.invoke.mockImplementation(async (name) =>
    name === "snapshot"
      ? {
          path: "C:\\film.mkv",
          "media-title": "Test film",
          duration: 3600,
          "time-pos": 600,
          pause: true,
          "idle-active": false,
          "track-list": [{ id: 1, type: "video" }],
          playlist: [{ id: 5, filename: "C:\\film.mkv", current: true }],
        }
      : name === "initial_files"
        ? []
        : null,
  );
  native.open.mockResolvedValue(null);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("React player with the Tauri IPC boundary", () => {
  it("changes every subtitle style through the dialog, sends mpv properties, and resets defaults", async () => {
    render(<App />);
    await screen.findByText("Test film");
    await userEvent.click(
      screen.getByRole("button", { name: "Subtitles and audio" }),
    );
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Appearance…" }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: "Subtitle appearance",
    });
    await userEvent.click(
      screen.getByRole("button", { name: "Font Segoe UI Semibold" }),
    );
    await userEvent.click(
      screen.getByRole("menuitemradio", { name: "Consolas" }),
    );
    const size = screen.getByRole("slider", { name: "Text size" });
    size.focus();
    fireEvent.keyDown(size, { key: "End" });
    const outline = screen.getByRole("slider", { name: "Outline thickness" });
    outline.focus();
    fireEvent.keyDown(outline, { key: "Home" });
    const position = screen.getByRole("slider", { name: "Vertical position" });
    position.focus();
    fireEvent.keyDown(position, { key: "Home" });
    fireEvent.keyDown(position, { key: "ArrowRight" });
    await userEvent.click(
      screen.getByRole("button", { name: "Text color: Yellow" }),
    );
    await userEvent.click(
      screen.getByRole("button", { name: "Outline color: White" }),
    );
    const appearance = {
      font: "Consolas",
      size: 72,
      color: "#FFE066",
      outlineColor: "#FFFFFF",
      outlineSize: 0,
      position: 1,
    } satisfies typeof defaultSubtitleAppearance;
    await waitFor(() => {
      for (const [name, value] of Object.entries(
        subtitleProperties(appearance),
      )) {
        expect(native.invoke).toHaveBeenCalledWith("mpv", {
          command: ["set_property", name, value],
        });
      }
    });
    expect(
      JSON.parse(localStorage.getItem(subtitleAppearanceKey) ?? "null"),
    ).toEqual(appearance);
    const before = native.invoke.mock.calls.length;
    fireEvent.keyDown(dialog, { key: "j" });
    expect(native.invoke.mock.calls.length).toBe(before);
    await userEvent.click(
      screen.getByRole("button", { name: "Reset to defaults" }),
    );
    await waitFor(() =>
      expect(localStorage.getItem(subtitleAppearanceKey)).toBe(
        JSON.stringify(defaultSubtitleAppearance),
      ),
    );
    await waitFor(() =>
      expect(native.invoke).toHaveBeenLastCalledWith("mpv", {
        command: ["set_property", "sub-pos", 100],
      }),
    );
    await userEvent.click(
      screen.getByRole("button", { name: "Close subtitle appearance" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("restores saved subtitle preferences at startup and after switching media", async () => {
    const appearance = {
      ...defaultSubtitleAppearance,
      size: 60,
      color: "#FFE066",
      position: 80,
    } satisfies typeof defaultSubtitleAppearance;
    localStorage.setItem(subtitleAppearanceKey, JSON.stringify(appearance));
    const view = render(<App />);
    await screen.findByText("Test film");
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["set_property", "sub-pos", 80],
      }),
    );
    native.invoke.mockClear();
    property("path", "C:\\other.mkv");
    await waitFor(() => {
      for (const [name, value] of Object.entries(
        subtitleProperties(appearance),
      )) {
        expect(native.invoke).toHaveBeenCalledWith("mpv", {
          command: ["set_property", name, value],
        });
      }
    });
    view.unmount();
    native.invoke.mockClear();
    render(<App />);
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["set_property", "sub-font-size", 60],
      }),
    );
    await userEvent.click(
      screen.getByRole("button", { name: "Subtitles and audio" }),
    );
    await userEvent.click(
      screen.getByRole("menuitem", { name: "Appearance…" }),
    );
    expect(
      screen
        .getByRole("slider", { name: "Text size" })
        .getAttribute("aria-valuenow"),
    ).toBe("60");
  });

  it.each(["invalid JSON", '{"size":-1}', '{"color":"not-a-color"}'])(
    "falls back safely for invalid subtitle preferences: %s",
    async (stored) => {
      localStorage.setItem(subtitleAppearanceKey, stored);
      render(<App />);
      await waitFor(() =>
        expect(native.invoke).toHaveBeenCalledWith("mpv", {
          command: ["set_property", "sub-font-size", 42],
        }),
      );
    },
  );

  it("reports a rejected subtitle property instead of silently claiming it applied", async () => {
    const original = native.invoke.getMockImplementation();
    native.invoke.mockImplementation(async (name, args) => {
      if (args?.command[1] === "sub-font-size") throw new Error("rejected");
      return original?.(name, args);
    });
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "Could not apply subtitle appearance",
      ),
    );
  });

  it("hydrates, reacts to mpv events, and sends playback and fullscreen commands", async () => {
    render(<App />);
    await screen.findByText("Test film");
    await userEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["set_property", "pause", false],
    });
    property("pause", false);
    expect(screen.getByRole("button", { name: "Pause" })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: "j" });
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["seek", -10, "relative+exact"],
    });
    fireEvent.keyDown(document.body, { key: "f" });
    await waitFor(() =>
      expect(native.window.setFullscreen).toHaveBeenCalledWith(true),
    );
    property("media-title", "New film");
    expect(screen.getByText("New film")).toBeTruthy();
  });
  it("opens media, saves resume position, appends queue files, and loads subtitles", async () => {
    render(<App />);
    await screen.findByText("Test film");
    native.open.mockResolvedValueOnce(["C:\\next.mkv", "C:\\next.srt"]);
    fireEvent.keyDown(document.body, { key: "o", ctrlKey: true });
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["sub-add", "C:\\next.srt", "select"],
      }),
    );
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["write-watch-later-config"],
    });
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["loadfile", "C:\\next.mkv", "replace"],
    });
    await userEvent.click(screen.getByRole("button", { name: "Queue" }));
    native.open.mockResolvedValueOnce(["C:\\queued.mkv"]);
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["loadfile", "C:\\queued.mkv", "append-play"],
      }),
    );
    await userEvent.click(
      screen.getByRole("button", { name: /Remove film.mkv/ }),
    );
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["playlist-remove", 0],
    });
  });
  it("uses shadcn menus and dialogs without leaking global shortcuts into them", async () => {
    render(<App />);
    await screen.findByText("Test film");
    await userEvent.click(
      screen.getByRole("button", { name: "Playback speed" }),
    );
    await userEvent.click(screen.getByRole("menuitemradio", { name: "1.5×" }));
    expect(native.invoke).toHaveBeenCalledWith("mpv", {
      command: ["set_property", "speed", 1.5],
    });
    fireEvent.keyDown(document.body, { key: "?" });
    const dialog = await screen.findByRole("dialog");
    const count = native.invoke.mock.calls.length;
    fireEvent.keyDown(dialog, { key: "j" });
    expect(native.invoke.mock.calls.length).toBe(count);
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
  it("restores a saved zero volume and cleans every listener on StrictMode unmount", async () => {
    localStorage.setItem("volume", "0");
    const view = render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    await screen.findByText("Test film");
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["set_property", "volume", 0],
      }),
    );
    expect(native.listeners.get("mpv")?.size).toBe(1);
    view.unmount();
    expect(
      [...native.listeners.values()].every((handlers) => handlers.size === 0),
    ).toBe(true);
  });
  it("receives native file drops and reports playback errors", async () => {
    render(<App />);
    await screen.findByText("Test film");
    emit("tauri://drag-enter", {});
    expect(screen.getByText("Drop to play")).toBeTruthy();
    emit("tauri://drag-drop", {
      paths: ["C:\\dropped.mkv"],
      position: { x: 0, y: 0 },
    });
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["loadfile", "C:\\dropped.mkv", "replace"],
      }),
    );
    emit("mpv", { event: "end-file", reason: "error" });
    expect(screen.getByRole("status").textContent).toBe(
      "This file cannot be played",
    );
  });
  it("gives sliders accessible names and keeps their arrow keys out of global seeking", async () => {
    render(<App />);
    await screen.findByText("Test film");
    const volume = screen.getByRole("slider", { name: "Volume" });
    const seek = screen.getByRole("slider", { name: "Seek" });
    expect(seek.getAttribute("aria-valuetext")).toBe("10:00 of 1:00:00");
    volume.focus();
    fireEvent.keyDown(volume, { key: "ArrowLeft" });
    await waitFor(() =>
      expect(native.invoke).toHaveBeenCalledWith("mpv", {
        command: ["set_property", "volume", 99],
      }),
    );
    expect(native.invoke).not.toHaveBeenCalledWith("mpv", {
      command: ["seek", -5, "relative+exact"],
    });
  });
  it("keeps property events received during snapshot initialization", async () => {
    let finishSnapshot: ((value: unknown) => void) | undefined;
    native.invoke.mockImplementation(async (name) => {
      if (name === "snapshot")
        return new Promise((resolve) => {
          finishSnapshot = resolve;
        });
      return name === "initial_files" ? [] : null;
    });
    render(<App />);
    await waitFor(() => expect(finishSnapshot).toBeDefined());
    property("media-title", "Newest title");
    await act(async () => finishSnapshot?.({ "media-title": "Stale title" }));
    expect(screen.getByText("Newest title")).toBeTruthy();
    expect(screen.queryByText("Stale title")).toBeNull();
  });
});
