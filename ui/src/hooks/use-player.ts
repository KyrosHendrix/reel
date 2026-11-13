import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { z } from "zod";
import {
  readSubtitleAppearance,
  subtitleAppearanceKey,
  subtitleAppearanceSchema,
  subtitleProperties,
  type SubtitleAppearance,
} from "@/lib/subtitle-appearance";
import {
  applyProperty,
  clock,
  mediaFilters,
  mpvEventSchema,
  playerSchema,
  repeats,
  shouldRemember,
  speeds,
  subtitleExtensions,
  trackName,
} from "@/lib/player-state";

export function usePlayer() {
  const [state, setState] = useState(() => playerSchema.parse({}));
  const [subtitleAppearance, setSubtitleAppearance] = useState(
    readSubtitleAppearance,
  );
  const [engineReady, setEngineReady] = useState(false);
  const appearanceQueue = useRef(Promise.resolve());
  const current = useRef(state);
  const [message, setMessage] = useState("");
  const messageTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );
  const notify = useCallback((text: string) => {
    setMessage(text);
    clearTimeout(messageTimer.current);
    messageTimer.current = setTimeout(() => setMessage(""), 1800);
  }, []);
  const update = useCallback((name: string, data: unknown) => {
    current.current = applyProperty(current.current, name, data);
    setState(current.current);
  }, []);

  const actions = useMemo(() => {
    const command = async (...command: (string | number | boolean)[]) => {
      try {
        return await invoke<unknown>("mpv", { command });
      } catch {
        notify("Playback command failed");
        return null;
      }
    };
    const property = (name: string, value: string | number | boolean) =>
      command("set_property", name, value);
    const openPaths = async (paths: string[], append = false) => {
      const isSubtitle = (path: string) =>
        subtitleExtensions.some((ext) =>
          path.toLowerCase().endsWith(`.${ext}`),
        );
      const media = paths.filter((path) => !isSubtitle(path));
      if (media.length) {
        if (!append && shouldRemember(current.current))
          await command("write-watch-later-config");
        for (const [i, path] of media.entries())
          await command(
            "loadfile",
            path,
            i === 0 && !append ? "replace" : "append-play",
          );
        if (!append) await property("pause", false);
      }
      for (const path of paths.filter(isSubtitle))
        await command("sub-add", path, "select");
    };
    const openFiles = async (append = false, subtitles = false) => {
      try {
        const picked = await open({
          multiple: true,
          filters: subtitles
            ? [{ name: "Subtitles", extensions: subtitleExtensions }]
            : mediaFilters,
        });
        if (picked)
          await openPaths(
            typeof picked === "string" ? [picked] : picked,
            append,
          );
      } catch {
        notify("Could not open the file picker");
      }
    };
    const togglePause = async () => {
      const s = current.current;
      if (s["idle-active"]) return;
      if (s.pause && s.duration && s["time-pos"] >= s.duration - 0.25)
        await command("seek", 0, "absolute");
      await property("pause", !s.pause);
    };
    const seekBy = (delta: number) => {
      const s = current.current;
      if (s["idle-active"]) return;
      const time = Math.max(0, Math.min(s.duration, s["time-pos"] + delta));
      update("time-pos", time);
      notify(`${clock(time)} / ${clock(s.duration)}`);
      return command("seek", delta, "relative+exact");
    };
    const setVolume = (value: number) => {
      const volume = Math.max(0, Math.min(150, Math.round(value)));
      update("volume", volume);
      update("mute", false);
      localStorage.setItem("volume", String(volume));
      void property("mute", false);
      return property("volume", volume);
    };
    const changeVolume = (delta: number) => {
      const volume = Math.max(
        0,
        Math.min(150, Math.round(current.current.volume / 5) * 5 + delta),
      );
      notify(`Volume ${volume}%`);
      return setVolume(volume);
    };
    const setSpeed = (value: number) => {
      notify(`${value}×`);
      return property("speed", value);
    };
    let pendingSeek: { fraction: number; exact: boolean } | null = null;
    let seeking = false;
    const seek = async (fraction: number, exact: boolean) => {
      pendingSeek = { fraction, exact };
      if (seeking) return;
      seeking = true;
      while (pendingSeek) {
        const next = pendingSeek;
        pendingSeek = null;
        await command(
          "seek",
          next.fraction * 100,
          next.exact ? "absolute-percent+exact" : "absolute-percent+keyframes",
        );
      }
      seeking = false;
    };
    return {
      setSubtitleAppearance: (value: SubtitleAppearance) => {
        const appearance = subtitleAppearanceSchema.parse(value);
        setSubtitleAppearance(appearance);
        try {
          localStorage.setItem(
            subtitleAppearanceKey,
            JSON.stringify(appearance),
          );
        } catch {
          notify("Subtitle appearance could not be saved");
        }
      },
      command,
      property,
      openPaths,
      openFiles,
      togglePause,
      seekBy,
      seek,
      setVolume,
      changeVolume,
      setSpeed,
      toggleMute: () => {
        notify(current.current.mute ? "Unmuted" : "Muted");
        return property("mute", !current.current.mute);
      },
      previous: () =>
        current.current["time-pos"] > 3 || current.current.playlist.length < 2
          ? command("seek", 0, "absolute")
          : command("playlist-prev"),
      cycleRepeat: async () => {
        const s = current.current;
        await property("loop-file", repeats(s["loop-playlist"]) ? "inf" : "no");
        await property(
          "loop-playlist",
          !repeats(s["loop-playlist"]) && !repeats(s["loop-file"])
            ? "inf"
            : "no",
        );
      },
      stepSpeed: (direction: number) => {
        const steps = [0.25, ...speeds, 3, 4];
        const speed = current.current.speed;
        const next =
          direction > 0
            ? steps.find((v) => v > speed + 0.001)
            : steps.findLast((v) => v < speed - 0.001);
        if (next) return setSpeed(next);
      },
      cycleTrack: async (type: "audio" | "sub") => {
        const tracks = current.current["track-list"].filter(
          (t) => t.type === type,
        );
        if (!tracks.length)
          return notify(`No ${type === "sub" ? "subtitle" : "audio"} tracks`);
        const key = type === "sub" ? "sid" : "aid";
        await command("cycle", key);
        const id = await command("get_property", key);
        const track = tracks.find((t) => t.id === id);
        notify(track ? trackName(track) : "Off");
      },
      shiftSubtitles: async (delta: number) => {
        const previous = await command("get_property", "sub-delay");
        const delay =
          Math.round(
            ((typeof previous === "number" ? previous : 0) + delta) * 10,
          ) / 10;
        await property("sub-delay", delay);
        notify(`Subtitle delay ${delay > 0 ? "+" : ""}${delay.toFixed(1)}s`);
      },
      screenshot: async () => {
        if (current.current["idle-active"]) return;
        try {
          await invoke("mpv", { command: ["screenshot"] });
          notify("Screenshot saved to Pictures");
        } catch {
          notify("Screenshot failed");
        }
      },
    };
  }, [notify, update]);

  useEffect(() => {
    let disposed = false;
    let ready = false;
    const queued: z.infer<typeof mpvEventSchema>[] = [];
    let unlisten: UnlistenFn | undefined;
    const handle = (event: z.infer<typeof mpvEventSchema>) => {
      if (event.event === "property-change" && event.name) {
        update(event.name, event.data);
        if (event.name === "volume")
          localStorage.setItem("volume", String(current.current.volume));
      } else if (event.event === "end-file" && event.reason === "error")
        notify("This file cannot be played");
      else if (event.event === "engine-exit")
        notify("The playback engine stopped. Restart Reel.");
    };
    const init = async () => {
      const stop = await listen<unknown>("mpv", ({ payload }) => {
        if (disposed) return;
        const parsed = mpvEventSchema.safeParse(payload);
        if (parsed.success) {
          if (ready) handle(parsed.data);
          else queued.push(parsed.data);
        }
      });
      if (disposed) {
        stop();
        return;
      }
      unlisten = stop;
      const savedVolume = localStorage.getItem("volume");
      const snapshot = playerSchema.parse(await invoke<unknown>("snapshot"));
      if (disposed) return;
      current.current = snapshot;
      setState(snapshot);
      setEngineReady(true);
      ready = true;
      queued.forEach(handle);
      if (savedVolume !== null && Number.isFinite(Number(savedVolume)))
        await actions.property("volume", Number(savedVolume));
      const files = z
        .array(z.string())
        .parse(await invoke<unknown>("initial_files"));
      if (!disposed && files.length) await actions.openPaths(files);
    };
    void init().catch(() => {
      if (!disposed) notify("Could not connect to the playback engine");
    });
    return () => {
      disposed = true;
      unlisten?.();
      clearTimeout(messageTimer.current);
    };
  }, [actions, notify, update]);

  useEffect(() => {
    if (!engineReady) return;
    let disposed = false;
    appearanceQueue.current = appearanceQueue.current
      .then(async () => {
        for (const [name, value] of Object.entries(
          subtitleProperties(subtitleAppearance),
        )) {
          if (disposed) return;
          await invoke("mpv", { command: ["set_property", name, value] });
        }
      })
      .catch(() => {
        if (!disposed) notify("Could not apply subtitle appearance");
      });
    return () => {
      disposed = true;
    };
  }, [engineReady, subtitleAppearance, state.path, notify]);

  useEffect(() => {
    const title = state["media-title"];
    document.title = title ? `${title} - Reel` : "Reel";
    void getCurrentWindow()
      .setTitle(document.title)
      .catch(() => notify("Could not update the window title"));
  }, [state["media-title"], notify]);

  return { state, actions, subtitleAppearance, message, notify };
}
