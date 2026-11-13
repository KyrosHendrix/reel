import { useState } from "react";
import {
  Expand,
  Shrink,
  Pause,
  Play,
  SkipBack,
  SkipForward,
  RotateCcw,
  RotateCw,
  Volume2,
  VolumeX,
  ListVideo,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { Progress } from "@/components/ui/progress";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
} from "@/components/ui/dropdown-menu";
import { IconButton } from "@/components/icon-button";
import { TrackMenu } from "@/components/track-menu";
import { cn } from "@/lib/utils";
import { chromeClasses, surfaceVariants } from "@/components/ui/surface";
import { clock, repeats, speeds } from "@/lib/player-state";
import type { usePlayer } from "@/hooks/use-player";

export function PlayerControls({
  state,
  actions,
  subtitleAppearance,
  fullscreen,
  toggleFullscreen,
  queueOpen,
  toggleQueue,
  onMenuChange,
}: Pick<
  ReturnType<typeof usePlayer>,
  "state" | "actions" | "subtitleAppearance"
> & {
  fullscreen: boolean;
  toggleFullscreen: () => void;
  queueOpen: boolean;
  toggleQueue: () => void;
  onMenuChange: (open: boolean) => void;
}) {
  const [scrub, setScrub] = useState<number | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const [remaining, setRemaining] = useState(
    () => localStorage.getItem("remaining") === "1",
  );
  const time = scrub ?? state["time-pos"];
  const chapter =
    hover === null
      ? null
      : state["chapter-list"].findLast((c) => c.time <= hover);
  const last =
    state.playlist.findIndex((e) => e.current) >= state.playlist.length - 1;
  return (
    <section
      id="controls"
      data-player-chrome
      className={cn(
        surfaceVariants(),
        chromeClasses,
        "absolute bottom-4 left-1/2 w-[min(640px,calc(100%-32px))] -translate-x-1/2 rounded-2xl px-3 pt-2 pb-1.5 max-[700px]:bottom-2.5 max-[700px]:w-[calc(100%-20px)] max-[700px]:p-2",
      )}
      aria-label="Playback controls"
    >
      <div className="flex items-center justify-between gap-3 max-[700px]:gap-1">
        <div className="flex min-w-0 flex-1 items-center gap-1 max-[700px]:gap-0">
          <IconButton
            size="icon-sm"
            label={state.mute ? "Unmute" : "Mute"}
            shortcut="M"
            onClick={() => void actions.toggleMute()}
          >
            {state.mute || !state.volume ? <VolumeX /> : <Volume2 />}
          </IconButton>
          <Slider
            className="ml-1.5 max-w-20 max-[700px]:max-w-[55px]"
            aria-label="Volume"
            min={0}
            max={100}
            step={1}
            value={[state.mute ? 0 : Math.min(state.volume, 100)]}
            onValueChange={([value]) => void actions.setVolume(value)}
          />
        </div>
        <div className="flex items-center gap-1 max-[700px]:gap-0">
          <IconButton
            size="icon-sm"
            className="max-[700px]:hidden"
            label="Previous"
            shortcut="P"
            onClick={() => void actions.previous()}
          >
            <SkipBack />
          </IconButton>
          <IconButton
            size="icon-sm"
            className="max-[700px]:hidden"
            label="Back 10 seconds"
            shortcut="J"
            onClick={() => void actions.seekBy(-10)}
          >
            <RotateCcw />
          </IconButton>
          <IconButton
            size="icon-sm"
            className="size-10 rounded-full"
            label={state.pause ? "Play" : "Pause"}
            shortcut="Space"
            disabled={state["idle-active"]}
            onClick={() => void actions.togglePause()}
          >
            {state.pause ? (
              <Play className="size-[22px]" />
            ) : (
              <Pause className="size-[22px]" />
            )}
          </IconButton>
          <IconButton
            size="icon-sm"
            className="max-[700px]:hidden"
            label="Forward 10 seconds"
            shortcut="L"
            onClick={() => void actions.seekBy(10)}
          >
            <RotateCw />
          </IconButton>
          <IconButton
            size="icon-sm"
            className="max-[700px]:hidden"
            label="Next"
            shortcut="N"
            disabled={last && !repeats(state["loop-playlist"])}
            onClick={() => void actions.command("playlist-next")}
          >
            <SkipForward />
          </IconButton>
        </div>
        <div className="flex min-w-0 flex-1 items-center justify-end gap-1 max-[700px]:gap-0 max-[700px]:[&_button]:w-8 max-[700px]:[&_button]:p-0">
          <TrackMenu
            state={state}
            actions={actions}
            subtitleAppearance={subtitleAppearance}
            onOpenChange={onMenuChange}
          />
          <DropdownMenu onOpenChange={onMenuChange}>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="sm" aria-label="Playback speed">
                {state.speed}×
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent side="top" align="end">
              <DropdownMenuRadioGroup
                value={String(state.speed)}
                onValueChange={(value) => void actions.setSpeed(Number(value))}
              >
                {speeds.map((speed) => (
                  <DropdownMenuRadioItem key={speed} value={String(speed)}>
                    {speed === 1 ? "Normal" : `${speed}×`}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
          <IconButton
            size="icon-sm"
            label="Queue"
            shortcut="Q"
            aria-expanded={queueOpen}
            onClick={toggleQueue}
          >
            <ListVideo />
          </IconButton>
          <IconButton
            size="icon-sm"
            label={fullscreen ? "Exit full screen" : "Full screen"}
            shortcut="F"
            onClick={toggleFullscreen}
          >
            {fullscreen ? <Shrink /> : <Expand />}
          </IconButton>
        </div>
      </div>
      <div className="mt-0.5 flex items-center justify-between gap-3 max-[700px]:gap-1">
        <span className="min-w-11 p-0 text-center text-[11px] tracking-[0.02em] text-[#ffffffc7] tabular-nums [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:text-foreground">
          {clock(time)}
        </span>
        <div
          className="relative flex-1 py-2 [&_[data-slot=slider-track]]:bg-[#ffffff1a]"
          onPointerMove={(event) => {
            const rect = event.currentTarget.getBoundingClientRect();
            setHover(
              Math.max(
                0,
                Math.min(1, (event.clientX - rect.left) / rect.width),
              ) * state.duration,
            );
          }}
          onPointerLeave={() => setHover(null)}
        >
          <Progress
            className="pointer-events-none absolute inset-x-0 top-2 h-1.5 bg-transparent [&_[data-slot=progress-indicator]]:bg-[#ffffff38]"
            aria-label="Buffered"
            value={
              state.duration
                ? (state["demuxer-cache-time"] / state.duration) * 100
                : 0
            }
          />
          <Slider
            aria-label="Seek"
            aria-valuetext={`${clock(time)} of ${clock(state.duration)}`}
            min={0}
            max={state.duration || 1}
            step={0.1}
            disabled={!state.duration}
            value={[Math.min(time, state.duration || 1)]}
            onValueChange={([value]) => {
              setScrub(value);
              void actions.seek(value / state.duration, false);
            }}
            onValueCommit={([value]) => {
              void actions
                .seek(value / state.duration, true)
                .then(() => setScrub(null));
            }}
          />
          <div
            className="pointer-events-none absolute inset-x-0 inset-y-2"
            aria-hidden="true"
          >
            {state.duration > 0 &&
              state["chapter-list"]
                .filter((c) => c.time > 0)
                .map((c, i) => (
                  <i
                    className="absolute top-0 h-1.5 w-0.5 bg-[#111b]"
                    key={i}
                    style={{ left: `${(c.time / state.duration) * 100}%` }}
                  />
                ))}
          </div>
          {hover !== null && state.duration > 0 && (
            <output
              className={cn(
                surfaceVariants({ depth: "small" }),
                "pointer-events-none absolute bottom-7 -translate-x-1/2 rounded-lg px-2.5 py-1.5 text-center whitespace-nowrap tabular-nums",
              )}
              style={{
                left: `${Math.max(5, Math.min(95, (hover / state.duration) * 100))}%`,
              }}
            >
              {clock(hover)}
              {chapter?.title && (
                <span className="block max-w-[180px] truncate text-muted-foreground">
                  {chapter.title}
                </span>
              )}
            </output>
          )}
        </div>
        <Button
          className="min-w-11 p-0 text-center text-[11px] tracking-[0.02em] text-[#ffffffc7] tabular-nums [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:text-foreground"
          variant="ghost"
          size="xs"
          aria-label="Toggle remaining time"
          onClick={() =>
            setRemaining((value) => {
              localStorage.setItem("remaining", value ? "0" : "1");
              return !value;
            })
          }
        >
          {remaining
            ? `-${clock(state.duration - time)}`
            : clock(state.duration)}
        </Button>
      </div>
    </section>
  );
}
