import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { z } from "zod";
import { applyProperty, playerSchema } from "./player-state";

export function setupBrowserPreview(): void {
  let state = playerSchema.parse({
    path: "preview.mp4",
    "media-title": "Reel preview",
    duration: 7144,
    "time-pos": 7,
    "demuxer-cache-time": 600,
    pause: true,
    "idle-active": false,
    "track-list": [
      { id: 1, type: "video", selected: true },
      { id: 2, type: "audio", title: "English", selected: true },
      { id: 3, type: "audio", title: "Commentary" },
      { id: 4, type: "sub", title: "English", selected: true },
      { id: 5, type: "sub", title: "Filipino" },
    ],
    "chapter-list": [
      { time: 0, title: "Opening" },
      { time: 1800, title: "Chapter 2" },
      { time: 3600, title: "Chapter 3" },
    ],
    playlist: [
      { id: 1, filename: "preview.mp4", title: "Reel preview", current: true },
      { id: 2, filename: "next.mp4", title: "Next in queue" },
    ],
  });
  const update = (name: string, value: unknown) => {
    state = applyProperty(state, name, value);
    void emit("mpv", { event: "property-change", name, data: value });
  };
  const selectPlaylist = (index: number) => {
    const entry = state.playlist[index];
    if (!entry) return;
    update(
      "playlist",
      state.playlist.map((item, i) => ({ ...item, current: i === index })),
    );
    update("media-title", entry.title || entry.filename);
    update("path", entry.filename);
    update("time-pos", 0);
  };
  const selectTrack = (name: string, value: string | number | boolean) => {
    const type = name === "sid" ? "sub" : "audio";
    update(
      "track-list",
      state["track-list"].map((track) =>
        track.type === type
          ? { ...track, selected: track.id === value }
          : track,
      ),
    );
  };
  mockWindows("main");
  mockIPC(
    (name, payload) => {
      if (name === "snapshot") return structuredClone(state);
      if (name === "initial_files") return [];
      if (name === "plugin:dialog|open") return null;
      if (name === "plugin:window|is_maximized") return false;
      if (name !== "mpv") return null;
      const parsed = z
        .object({
          command: z.array(z.union([z.string(), z.number(), z.boolean()])),
        })
        .safeParse(payload);
      if (!parsed.success) return null;
      const [command, key, value] = parsed.data.command;
      if (
        command === "set_property" &&
        typeof key === "string" &&
        value !== undefined
      ) {
        if (key === "sid" || key === "aid") selectTrack(key, value);
        else if (key === "playlist-pos" && typeof value === "number")
          selectPlaylist(value);
        else update(key, value);
      }
      if (command === "seek" && typeof key === "number") {
        const time =
          typeof value === "string" && value.startsWith("absolute-percent")
            ? (state.duration * key) / 100
            : value === "absolute"
              ? key
              : state["time-pos"] + key;
        update("time-pos", Math.max(0, Math.min(state.duration, time)));
      }
      if (command === "playlist-remove" && typeof key === "number")
        update(
          "playlist",
          state.playlist.filter((_, index) => index !== key),
        );
      if (command === "playlist-next")
        selectPlaylist(state.playlist.findIndex((entry) => entry.current) + 1);
      if (command === "playlist-prev")
        selectPlaylist(state.playlist.findIndex((entry) => entry.current) - 1);
      return null;
    },
    { shouldMockEvents: true },
  );
  document.body.style.backgroundColor = "#141416";
  const timer = setInterval(() => {
    if (!state.pause && !state["idle-active"]) {
      update(
        "time-pos",
        Math.min(state.duration, state["time-pos"] + state.speed),
      );
      if (state["time-pos"] >= state.duration) update("pause", true);
    }
  }, 1000);
  import.meta.hot?.dispose(() => clearInterval(timer));
}
