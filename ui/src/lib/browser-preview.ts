import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { z } from "zod";
import { playerSchema } from "./player-state";
import { actionSchema, initialView } from "./player-api";

export function setupBrowserPreview(): void {
  const state = playerSchema.parse({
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
  let view = { ...structuredClone(initialView), state };
  const selectQueue = (index: number) => {
    const entry = view.state.playlist[index];
    if (!entry) return;
    view.state.playlist = view.state.playlist.map((item, i) => ({ ...item, current: i === index }));
    view.state.path = entry.filename;
    view.state["media-title"] = entry.title || entry.filename;
    view.state["time-pos"] = 0;
  };
  mockWindows("main");
  mockIPC((name, payload) => {
    if (name === "player_snapshot") return structuredClone(view);
    if (name === "plugin:window|is_maximized") return false;
    if (name !== "player_action") return null;
    const { action } = z.object({ action: actionSchema }).parse(payload);
    switch (action.type) {
      case "toggle_pause": view.state.pause = !view.state.pause; break;
      case "toggle_mute": view.state.mute = !view.state.mute; break;
      case "set_volume": view.state.volume = action.value; view.state.mute = false; break;
      case "change_volume": view.state.volume = Math.max(0, Math.min(150, view.state.volume + action.delta)); break;
      case "set_speed": view.state.speed = action.value; break;
      case "step_speed": view.state.speed = Math.max(0.25, view.state.speed + action.direction * 0.25); break;
      case "seek_by": view.state["time-pos"] = Math.max(0, Math.min(view.state.duration, view.state["time-pos"] + action.delta)); break;
      case "seek": case "jump": view.state["time-pos"] = action.fraction * view.state.duration; break;
      case "select_queue": selectQueue(action.index); break;
      case "remove_queue": view.state.playlist = view.state.playlist.filter((_, index) => index !== action.index); break;
      case "next": selectQueue(view.state.playlist.findIndex((item) => item.current) + 1); break;
      case "previous": selectQueue(view.state.playlist.findIndex((item) => item.current) - 1); break;
      case "select_track": view.state["track-list"] = view.state["track-list"].map((track) => track.type === action.track_type ? { ...track, selected: track.id === action.id } : track); break;
      case "cycle_repeat": {
        const all = view.state["loop-playlist"] === "inf";
        const one = view.state["loop-file"] === "inf";
        view.state["loop-file"] = all ? "inf" : "no";
        view.state["loop-playlist"] = !all && !one ? "inf" : "no";
        break;
      }
      case "set_subtitle_appearance": view.preferences.subtitleAppearance = action.value; break;
      case "toggle_remaining": view.preferences.remaining = !view.preferences.remaining; break;
    }
    view = { ...view, revision: view.revision + 1 };
    void emit("player-state", structuredClone(view));
    return structuredClone(view);
  }, { shouldMockEvents: true });
  document.body.style.backgroundColor = "#141416";
  const timer = setInterval(() => {
    if (!view.state.pause && !view.state["idle-active"]) {
      view.state["time-pos"] = Math.min(view.state.duration, view.state["time-pos"] + view.state.speed);
      if (view.state["time-pos"] >= view.state.duration) view.state.pause = true;
      view.revision++;
      void emit("player-state", structuredClone(view));
    }
  }, 1000);
  import.meta.hot?.dispose(() => clearInterval(timer));
}
