import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { IconButton } from "@/components/icon-button";
import { fileName, repeats } from "@/lib/player-state";
import type { usePlayer } from "@/hooks/use-player";

export function PlayerQueue({
  state,
  actions,
}: Pick<ReturnType<typeof usePlayer>, "state" | "actions">) {
  return (
    <aside id="queue" className="chrome panel" aria-label="Queue">
      <header>
        <h2>Queue</h2>
        <Button
          variant="secondary"
          size="sm"
          onClick={() => void actions.cycleRepeat()}
        >
          {repeats(state["loop-file"])
            ? "Repeat one"
            : repeats(state["loop-playlist"])
              ? "Repeat all"
              : "Repeat off"}
        </Button>
        <Button
          variant="secondary"
          size="sm"
          onClick={() => void actions.openFiles(true)}
        >
          Add
        </Button>
      </header>
      <ScrollArea className="queue-scroll">
        <ol>
          {state.playlist.map((entry, index) => (
            <li
              key={entry.id}
              aria-current={entry.current ? "true" : undefined}
            >
              <Button
                className="queue-entry"
                variant="ghost"
                onClick={() => void actions.property("playlist-pos", index)}
              >
                {entry.title || fileName(entry.filename)}
              </Button>
              <IconButton
                label={`Remove ${entry.title || fileName(entry.filename)} from queue`}
                onClick={() => void actions.command("playlist-remove", index)}
              >
                <X />
              </IconButton>
            </li>
          ))}
        </ol>
        {!state.playlist.length && (
          <p className="queue-empty">Drop files here to queue them</p>
        )}
      </ScrollArea>
    </aside>
  );
}
