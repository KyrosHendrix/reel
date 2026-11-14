import {
  useCallback,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { z } from "zod";
import { LoaderCircle, Minus, Square, X, Music2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Kbd, KbdGroup } from "@/components/ui/kbd";
import { TooltipProvider } from "@/components/ui/tooltip";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { ScrollArea } from "@/components/ui/scroll-area";
import { IconButton } from "@/components/icon-button";
import { PlayerControls } from "@/components/player-controls";
import { PlayerQueue } from "@/components/player-queue";
import { cn } from "@/lib/utils";
import { chromeClasses, surfaceVariants } from "@/components/ui/surface";
import { usePlayer } from "@/hooks/use-player";

const shortcuts = [
  ["Play or pause", ["Space", "K"]],
  ["Seek 5 seconds", ["←", "→"]],
  ["Seek 10 seconds", ["J", "L"]],
  ["Jump to 0–90%", ["0–9"]],
  ["Step one frame", [",", "."]],
  ["Volume", ["↓", "↑"]],
  ["Mute", ["M"]],
  ["Speed", ["[", "]"]],
  ["Previous or next", ["P", "N"]],
  ["Cycle subtitles", ["C"]],
  ["Cycle audio track", ["A"]],
  ["Subtitle delay", ["Z", "X"]],
  ["Full screen", ["F", "F11"]],
  ["Queue", ["Q"]],
  ["Screenshot", ["S"]],
  ["Keep on top", ["T"]],
  ["Open file", ["Ctrl+O"]],
  ["Shortcuts", ["?"]],
] satisfies [string, string[]][];
const dropSchema = z.object({
  paths: z.array(z.string()),
  position: z.object({ x: z.number(), y: z.number() }),
});

export default function App() {
  const { state, actions, subtitleAppearance, remaining, message, notify } = usePlayer();
  const [queueOpen, setQueueOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const [dropping, setDropping] = useState(false);
  const [chrome, setChrome] = useState(true);
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );
  const press = useRef<{ x: number; y: number } | null>(null);
  const lastPointer = useRef("");
  const fitted = useRef<string | null>(null);
  const subtitlesActive = state["track-list"].some((track) => track.type === "sub" && track.selected);
  const canHide = useEffectEvent(
    () =>
      !state.pause &&
      !state["idle-active"] &&
      !helpOpen &&
      !menuOpen &&
      !document.querySelector(
        "[data-player-chrome]:hover, [data-player-chrome]:focus-within, [data-slot=slider][data-dragging]",
      ),
  );
  const wake = useCallback((delay = 2200) => {
    setChrome(true);
    clearTimeout(hideTimer.current);
    hideTimer.current = setTimeout(() => {
      if (canHide()) setChrome(false);
    }, delay);
  }, []);
  const windowAction = async (action: () => Promise<void>) => {
    try {
      await action();
    } catch {
      notify("Could not update the player window");
    }
  };
  const toggleFullscreen = async () => {
    try {
      await getCurrentWindow().setFullscreen(!fullscreen);
      setFullscreen(!fullscreen);
    } catch {
      notify("Could not change full screen");
    }
  };
  const togglePin = async () => {
    try {
      await getCurrentWindow().setAlwaysOnTop(!pinned);
      setPinned(!pinned);
      notify(pinned ? "Unpinned" : "Pinned on top");
    } catch {
      notify("Could not pin the player");
    }
  };
  useEffect(() => {
    wake();
    return () => clearTimeout(hideTimer.current);
  }, [wake, state.pause, state["idle-active"], helpOpen, menuOpen]);
  useEffect(() => {
    const margin =
      chrome && subtitlesActive
        ? Math.round(
            (((document.getElementById("controls")?.offsetHeight ?? 100) + 40) /
              innerHeight) *
              720,
          )
        : 36;
    void actions({ type: "set_subtitle_margin", value: margin });
  }, [chrome, subtitlesActive, actions]);
  useEffect(() => {
    let disposed = false;
    const fit = async () => {
      const params = state["video-params"];
      if (state["idle-active"]) fitted.current = null;
      if (
        !params ||
        !state.path ||
        fitted.current === state.path ||
        fullscreen ||
        (await getCurrentWindow().isMaximized()) ||
        disposed
      )
        return;
      const aspect = params.dw / params.dh;
      let width = Math.min(Math.max(innerWidth, 640), screen.availWidth * 0.92);
      let height = width / aspect;
      if (height > screen.availHeight * 0.92) {
        height = screen.availHeight * 0.92;
        width = height * aspect;
      }
      fitted.current = state.path;
      await getCurrentWindow().setSize(
        new LogicalSize(Math.round(width), Math.round(height)),
      );
    };
    void fit().catch(() => notify("Could not fit the window to the video"));
    return () => {
      disposed = true;
    };
  }, [
    state.path,
    state["video-params"],
    state["idle-active"],
    fullscreen,
    notify,
  ]);

  const onDrop = useEffectEvent((payload: unknown) => {
    setDropping(false);
    const parsed = dropSchema.safeParse(payload);
    if (!parsed.success) return;
    const queue = document.getElementById("queue");
    const append =
      queueOpen &&
      queue !== null &&
      parsed.data.position.x / devicePixelRatio >=
        queue.getBoundingClientRect().left;
    void actions({ type: "open_paths", paths: parsed.data.paths, append });
  });
  const onKey = useEffectEvent((event: KeyboardEvent) => {
    if (event.altKey || event.metaKey || event.defaultPrevented) return;
    if (event.key === "Tab") {
      wake();
      return;
    }
    const target = event.target;
    if (
      target instanceof HTMLElement &&
      (target.isContentEditable ||
        target.closest(
          "input, textarea, [role=slider], [role=menu], [role=dialog]",
        ))
    )
      return;
    if (event.key === "Escape") {
      if (fullscreen && !helpOpen && !menuOpen) void toggleFullscreen();
      return;
    }
    if (helpOpen || menuOpen) return;
    if (
      (event.key === " " || event.key === "Enter") &&
      target instanceof HTMLElement &&
      target.closest("button")
    )
      return;
    if (event.ctrlKey) {
      if (event.key.toLowerCase() === "o") {
        event.preventDefault();
        void actions({ type: "open_files", append: false, subtitles: false });
      }
      return;
    }
    const key = event.key.toLowerCase();
    const keymap: Record<string, () => unknown> = {
      " ": () => actions({ type: "toggle_pause" }),
      k: () => actions({ type: "toggle_pause" }),
      arrowleft: () => actions({ type: "seek_by", delta: -5 }),
      arrowright: () => actions({ type: "seek_by", delta: 5 }),
      j: () => actions({ type: "seek_by", delta: -10 }),
      l: () => actions({ type: "seek_by", delta: 10 }),
      arrowup: () => actions({ type: "change_volume", delta: 5 }),
      arrowdown: () => actions({ type: "change_volume", delta: -5 }),
      m: () => actions({ type: "toggle_mute" }),
      ",": () => actions({ type: "frame_step", backwards: true }),
      ".": () => actions({ type: "frame_step", backwards: false }),
      "[": () => actions({ type: "step_speed", direction: -1 }),
      "]": () => actions({ type: "step_speed", direction: 1 }),
      p: () => actions({ type: "previous" }),
      n: () => actions({ type: "next" }),
      c: () => actions({ type: "cycle_track", track_type: "sub" }),
      a: () => actions({ type: "cycle_track", track_type: "audio" }),
      z: () => actions({ type: "shift_subtitles", delta: -0.1 }),
      x: () => actions({ type: "shift_subtitles", delta: 0.1 }),
      f: toggleFullscreen,
      f11: toggleFullscreen,
      enter: toggleFullscreen,
      q: () => setQueueOpen((open) => !open),
      s: () => actions({ type: "screenshot" }),
      t: togglePin,
      "?": () => setHelpOpen((open) => !open),
    };
    if (/^[0-9]$/.test(key)) {
      event.preventDefault();
      if (state.duration)
        void actions({ type: "jump", fraction: Number(key) / 10 });
      return;
    }
    const run = keymap[key];
    if (run) {
      event.preventDefault();
      void run();
      wake();
    }
  });
  useEffect(() => {
    let disposed = false;
    const stops: UnlistenFn[] = [];
    const add = async (name: string, handler: (payload: unknown) => void) => {
      const stop = await listen<unknown>(name, ({ payload }) => {
        if (!disposed) handler(payload);
      });
      if (disposed) stop();
      else stops.push(stop);
    };
    void Promise.all([
      add("tauri://drag-enter", () => setDropping(true)),
      add("tauri://drag-leave", () => setDropping(false)),
      add("tauri://drag-drop", (payload) => onDrop(payload)),
    ]).catch(() => {
      if (!disposed) notify("Could not enable file drops");
    });
    const paste = (event: ClipboardEvent) => {
      const text =
        event.clipboardData?.getData("text").trim().replace(/^"|"$/g, "") ?? "";
      if (/^(https?:\/\/|[a-z]:[\\/]|\\\\)/i.test(text))
        void actions({ type: "open_paths", paths: [text], append: false });
    };
    const key = (event: KeyboardEvent) => onKey(event);
    const wheel = (event: WheelEvent) => {
      if (
        event.target instanceof Element &&
        !event.target.closest("[role=menu], #queue, [role=dialog]")
      )
        void actions({ type: "change_volume", delta: event.deltaY < 0 ? 5 : -5 });
    };
    const context = (event: MouseEvent) => event.preventDefault();
    document.addEventListener("paste", paste);
    document.addEventListener("keydown", key);
    document.addEventListener("wheel", wheel, { passive: true });
    document.addEventListener("contextmenu", context);
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      document.removeEventListener("paste", paste);
      document.removeEventListener("keydown", key);
      document.removeEventListener("wheel", wheel);
      document.removeEventListener("contextmenu", context);
    };
  }, [actions, notify]);

  return (
    <TooltipProvider delayDuration={550}>
      <div
        id="app"
        className="group/player fixed inset-0 data-[chrome=hidden]:cursor-none"
        data-chrome={chrome ? "shown" : "hidden"}
        data-fullscreen={fullscreen || undefined}
        onPointerMove={(event) => {
          const at = `${event.screenX},${event.screenY}`;
          if (at !== lastPointer.current) {
            lastPointer.current = at;
            wake();
          }
        }}
        onPointerDown={() => wake()}
        onPointerLeave={() => wake(500)}
      >
        <div
          id="surface"
          className="absolute inset-0"
          onPointerDown={(event) => {
            if (event.button === 0)
              press.current = { x: event.clientX, y: event.clientY };
          }}
          onPointerMove={(event) => {
            if (
              press.current &&
              !fullscreen &&
              Math.hypot(
                event.clientX - press.current.x,
                event.clientY - press.current.y,
              ) > 6
            ) {
              press.current = null;
              void windowAction(() => getCurrentWindow().startDragging());
            }
          }}
          onPointerCancel={() => {
            press.current = null;
          }}
          onClick={() => {
            if (press.current) void actions({ type: "toggle_pause" });
            press.current = null;
          }}
          onDoubleClick={() => void toggleFullscreen()}
        />
        {state["idle-active"] ? (
          <section
            id="empty"
            className="absolute inset-0 flex flex-col items-center justify-center gap-[18px] bg-[#141416] pb-20"
          >
            <img
              className="mb-2 size-[72px]"
              src="/logo.svg"
              alt=""
              draggable={false}
            />
            <h1 className="text-[23px] font-semibold tracking-[-0.5px]">
              Drop a file to play
            </h1>
            <p className="text-muted-foreground">
              Video, audio, a folder, or paste a link
            </p>
            <Button size="lg" onClick={() => void actions({ type: "open_files", append: false, subtitles: false })}>
              Open file <Kbd>Ctrl O</Kbd>
            </Button>
            <Button
              className="text-muted-foreground"
              variant="ghost"
              size="sm"
              onClick={() => setHelpOpen(true)}
            >
              Press <Kbd>?</Kbd> for shortcuts
            </Button>
          </section>
        ) : (
          !state["track-list"].some((t) => t.type === "video") && (
            <section
              id="audio"
              className="absolute inset-0 flex flex-col items-center justify-center gap-[18px] bg-[#141416] pb-20 pointer-events-none"
            >
              <Music2 className="size-20 opacity-50" />
              <p className="max-w-3/4 truncate text-lg">
                {state["media-title"]}
              </p>
            </section>
          )
        )}
        {(state.seeking || state["paused-for-cache"]) && (
          <div
            id="spinner"
            className="pointer-events-none absolute inset-0 grid place-items-center"
            role="status"
            aria-label="Buffering"
          >
            <LoaderCircle className="size-8 animate-spin" />
          </div>
        )}
        <div
          id="osd"
          className={cn(
            surfaceVariants({ depth: "small" }),
            "pointer-events-none absolute top-[65px] left-1/2 -translate-x-1/2 rounded-[10px] px-4 py-2 empty:hidden",
          )}
          role="status"
          aria-live="polite"
        >
          {message}
        </div>
        {dropping && (
          <div
            id="drop"
            className="pointer-events-none absolute inset-3 z-40 grid place-items-center rounded-[20px] border-2 border-dashed border-white/50 bg-[#141416eb] text-2xl"
          >
            Drop to play
          </div>
        )}
        <header
          id="topbar"
          className={cn(
            chromeClasses,
            "absolute inset-x-0 top-0 flex h-12 items-center justify-between bg-[linear-gradient(#0009,transparent)] pl-[18px]",
          )}
          data-player-chrome
          data-tauri-drag-region
        >
          <span className="truncate" data-tauri-drag-region>
            {state["media-title"] || "Reel"}
          </span>
          <div className="flex self-start group-data-[fullscreen]/player:hidden [&_button]:h-[34px] [&_button]:w-[46px] [&_button]:rounded-none">
            <IconButton
              label="Minimize"
              onClick={() =>
                void windowAction(() => getCurrentWindow().minimize())
              }
            >
              <Minus className="size-3" />
            </IconButton>
            <IconButton
              label="Maximize"
              onClick={() =>
                void windowAction(() => getCurrentWindow().toggleMaximize())
              }
            >
              <Square className="size-3" />
            </IconButton>
            <IconButton
              label="Close"
              className="hover:bg-[#c42b1c] dark:hover:bg-[#c42b1c]"
              onClick={() =>
                void windowAction(() => getCurrentWindow().close())
              }
            >
              <X className="size-3" />
            </IconButton>
          </div>
        </header>
        {queueOpen && <PlayerQueue state={state} actions={actions} />}
        <PlayerControls
          state={state}
          actions={actions}
          subtitleAppearance={subtitleAppearance}
          remaining={remaining}
          fullscreen={fullscreen}
          toggleFullscreen={() => void toggleFullscreen()}
          queueOpen={queueOpen}
          toggleQueue={() => setQueueOpen((open) => !open)}
          onMenuChange={setMenuOpen}
        />
        <Dialog open={helpOpen} onOpenChange={setHelpOpen}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Keyboard shortcuts</DialogTitle>
              <DialogDescription>
                Control playback from your keyboard.
              </DialogDescription>
            </DialogHeader>
            <ScrollArea className="max-h-[65vh] overflow-y-auto">
              <dl>
                {shortcuts.map(([label, keys]) => (
                  <div
                    key={label}
                    className="flex justify-between gap-4 py-[7px]"
                  >
                    <dt className="text-muted-foreground">{label}</dt>
                    <dd>
                      <KbdGroup>
                        {keys.map((key) => (
                          <Kbd key={key}>{key}</Kbd>
                        ))}
                      </KbdGroup>
                    </dd>
                  </div>
                ))}
              </dl>
            </ScrollArea>
          </DialogContent>
        </Dialog>
      </div>
    </TooltipProvider>
  );
}
