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
import { clock, repeats, speeds } from "@/lib/player-state";
import type { usePlayer } from "@/hooks/use-player";

export function PlayerControls({
  state,
  actions,
  fullscreen,
  toggleFullscreen,
  queueOpen,
  toggleQueue,
  onMenuChange,
}: Pick<ReturnType<typeof usePlayer>, "state" | "actions"> & {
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
      className="chrome panel"
      aria-label="Playback controls"
    >
      <div className="controls-row">
        <div className="control-group volume-group">
          <IconButton
            label={state.mute ? "Unmute" : "Mute"}
            shortcut="M"
            onClick={() => void actions.toggleMute()}
          >
            {state.mute || !state.volume ? <VolumeX /> : <Volume2 />}
          </IconButton>
          <Slider
            className="volume-slider"
            aria-label="Volume"
            min={0}
            max={100}
            step={1}
            value={[state.mute ? 0 : Math.min(state.volume, 100)]}
            onValueChange={([value]) => void actions.setVolume(value)}
          />
        </div>
        <div className="control-group transport">
          <IconButton
            className="optional"
            label="Previous"
            shortcut="P"
            onClick={() => void actions.previous()}
          >
            <SkipBack />
          </IconButton>
          <IconButton
            className="optional"
            label="Back 10 seconds"
            shortcut="J"
            onClick={() => void actions.seekBy(-10)}
          >
            <RotateCcw />
          </IconButton>
          <IconButton
            className="play-button"
            label={state.pause ? "Play" : "Pause"}
            shortcut="Space"
            disabled={state["idle-active"]}
            onClick={() => void actions.togglePause()}
          >
            {state.pause ? <Play /> : <Pause />}
          </IconButton>
          <IconButton
            className="optional"
            label="Forward 10 seconds"
            shortcut="L"
            onClick={() => void actions.seekBy(10)}
          >
            <RotateCw />
          </IconButton>
          <IconButton
            className="optional"
            label="Next"
            shortcut="N"
            disabled={last && !repeats(state["loop-playlist"])}
            onClick={() => void actions.command("playlist-next")}
          >
            <SkipForward />
          </IconButton>
        </div>
        <div className="control-group end">
          <TrackMenu
            state={state}
            actions={actions}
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
            label="Queue"
            shortcut="Q"
            aria-expanded={queueOpen}
            onClick={toggleQueue}
          >
            <ListVideo />
          </IconButton>
          <IconButton
            label={fullscreen ? "Exit full screen" : "Full screen"}
            shortcut="F"
            onClick={toggleFullscreen}
          >
            {fullscreen ? <Shrink /> : <Expand />}
          </IconButton>
        </div>
      </div>
      <div className="controls-row scrub-row">
        <span className="time">{clock(time)}</span>
        <div
          className="seek-wrap"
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
            className="seek-cache"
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
          <div className="chapter-marks" aria-hidden="true">
            {state.duration > 0 &&
              state["chapter-list"]
                .filter((c) => c.time > 0)
                .map((c, i) => (
                  <i
                    key={i}
                    style={{ left: `${(c.time / state.duration) * 100}%` }}
                  />
                ))}
          </div>
          {hover !== null && state.duration > 0 && (
            <output
              className="seek-tip"
              style={{
                left: `${Math.max(5, Math.min(95, (hover / state.duration) * 100))}%`,
              }}
            >
              {clock(hover)}
              {chapter?.title && <span>{chapter.title}</span>}
            </output>
          )}
        </div>
        <Button
          className="time"
          variant="ghost"
          size="sm"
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
