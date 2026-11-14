import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { IconButton } from "@/components/icon-button";
import { cn } from "@/lib/utils";
import { chromeClasses, surfaceVariants } from "@/components/ui/surface";
import { fileName, repeats } from "@/lib/player-state";
import type { usePlayer } from "@/hooks/use-player";

export function PlayerQueue({
  state,
  actions,
}: Pick<ReturnType<typeof usePlayer>, "state" | "actions">) {
  return (
    <aside
      id="queue"
      data-player-chrome
      className={cn(
        surfaceVariants({ depth: "deep" }),
        chromeClasses,
        "absolute top-14 right-5 bottom-36 flex w-[min(340px,calc(100%-40px))] flex-col rounded-[18px] p-3",
      )}
      aria-label="Queue"
    >
      <header className="mb-3 flex items-center gap-2">
        <h2 className="flex-1 text-sm font-semibold">Queue</h2>
        <Button
          variant="secondary"
          size="sm"
          onClick={() => void actions({ type: "cycle_repeat" })}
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
          onClick={() => void actions({ type: "open_files", append: true, subtitles: false })}
        >
          Add
        </Button>
      </header>
      <ScrollArea className="min-h-0 flex-1">
        <ol>
          {state.playlist.map((entry, index) => (
            <li
              className="flex items-center rounded-lg aria-current:bg-[#ffffff12]"
              key={entry.id}
              aria-current={entry.current ? "true" : undefined}
            >
              <Button
                className="block min-w-0 flex-1 truncate text-left"
                variant="ghost"
                onClick={() => void actions({ type: "select_queue", index })}
              >
                {entry.title || fileName(entry.filename)}
              </Button>
              <IconButton
                label={`Remove ${entry.title || fileName(entry.filename)} from queue`}
                onClick={() => void actions({ type: "remove_queue", index })}
              >
                <X />
              </IconButton>
            </li>
          ))}
        </ol>
        {!state.playlist.length && (
          <p className="py-10 text-center text-muted-foreground">
            Drop files here to queue them
          </p>
        )}
      </ScrollArea>
    </aside>
  );
}
