import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { initialView, viewSchema, type PlayerAction } from "@/lib/player-api";

export function usePlayer() {
  const [view, setView] = useState(initialView);
  const revision = useRef(-1);
  const mounted = useRef(false);
  const nativeView = useRef(initialView);
  const appearanceDraft = useRef<{ value: typeof initialView.preferences.subtitleAppearance; id: number } | null>(null);
  const appearanceSequence = useRef(0);
  const appearanceRequests = useRef(Promise.resolve());
  const [message, setMessage] = useState("");
  const messageTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const notify = useCallback((text: string) => {
    setMessage(text);
    clearTimeout(messageTimer.current);
    messageTimer.current = setTimeout(() => setMessage(""), 1800);
  }, []);
  const update = useCallback((payload: unknown) => {
    const next = viewSchema.parse(payload);
    if (next.revision <= revision.current) return;
    revision.current = next.revision;
    nativeView.current = next;
    setView(appearanceDraft.current ? {
      ...next, preferences: { ...next.preferences, subtitleAppearance: appearanceDraft.current.value },
    } : next);
  }, []);
  const actions = useCallback(async (action: PlayerAction) => {
    const draftId = action.type === "set_subtitle_appearance" ? ++appearanceSequence.current : null;
    if (action.type === "set_subtitle_appearance" && draftId !== null) {
      appearanceDraft.current = { value: action.value, id: draftId };
      setView((current) => ({ ...current, preferences: { ...current.preferences, subtitleAppearance: action.value } }));
    }
    try {
      const send = () => invoke<unknown>("player_action", { action });
      const request = draftId === null ? send() : appearanceRequests.current.then(send);
      if (draftId !== null) appearanceRequests.current = request.then(() => {}, () => {});
      const result = await request;
      if (mounted.current) update(result);
    } catch {
      if (mounted.current) notify(
        action.type === "set_subtitle_appearance" ? "Could not apply subtitle appearance" :
        action.type === "open_files" ? "Could not open the file picker" :
        action.type === "screenshot" ? "Screenshot failed" : "Playback command failed",
      );
    } finally {
      if (draftId !== null && appearanceDraft.current?.id === draftId) {
        appearanceDraft.current = null;
        if (mounted.current) setView(nativeView.current);
      }
    }
  }, [notify, update]);

  useEffect(() => {
    let disposed = false;
    mounted.current = true;
    const stops: UnlistenFn[] = [];
    const subscribe = async (name: string, handler: (payload: unknown) => void) => {
      const stop = await listen<unknown>(name, ({ payload }) => {
        if (!disposed) handler(payload);
      });
      if (disposed) stop(); else stops.push(stop);
    };
    const init = async () => {
      await Promise.all([
        subscribe("player-state", (payload) => {
          const parsed = viewSchema.safeParse(payload);
          if (parsed.success) update(parsed.data);
        }),
        subscribe("player-notice", (payload) => {
          if (typeof payload === "string") notify(payload);
        }),
      ]);
      if (disposed) return;
      const read = (key: string) => {
        try { return localStorage.getItem(key); } catch { return null; }
      };
      const result = await invoke<unknown>("player_snapshot", {
        legacyPreferences: {
          volume: read("volume"), remaining: read("remaining"),
          subtitleAppearance: read("subtitle-appearance"),
        },
      });
      if (!disposed) update(result);
    };
    void init().catch(() => {
      if (!disposed) notify("Could not connect to the playback engine");
    });
    return () => {
      disposed = true;
      mounted.current = false;
      stops.forEach((stop) => stop());
      clearTimeout(messageTimer.current);
    };
  }, [notify, update]);

  useEffect(() => {
    document.title = view.state["media-title"] ? `${view.state["media-title"]} - Reel` : "Reel";
    void getCurrentWindow().setTitle(document.title).catch(() => notify("Could not update the window title"));
  }, [view.state["media-title"], notify]);

  return {
    state: view.state, actions, subtitleAppearance: view.preferences.subtitleAppearance,
    remaining: view.preferences.remaining, message, notify,
  };
}
