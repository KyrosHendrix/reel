import { Captions } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuItem,
} from "@/components/ui/dropdown-menu";
import { trackName } from "@/lib/player-state";
import type { usePlayer } from "@/hooks/use-player";

export function TrackMenu({
  state,
  actions,
  onOpenChange,
}: Pick<ReturnType<typeof usePlayer>, "state" | "actions"> & {
  onOpenChange: (open: boolean) => void;
}) {
  const subs = state["track-list"].filter((t) => t.type === "sub");
  const audio = state["track-list"].filter((t) => t.type === "audio");
  return (
    <DropdownMenu onOpenChange={onOpenChange}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="Subtitles and audio">
          <Captions />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        side="top"
        align="end"
        className="max-h-[60vh] overflow-y-auto"
      >
        <DropdownMenuLabel>Subtitles</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={String(subs.find((t) => t.selected)?.id ?? "no")}
          onValueChange={(id) =>
            void actions.property("sid", id === "no" ? id : Number(id))
          }
        >
          <DropdownMenuRadioItem value="no">Off</DropdownMenuRadioItem>
          {subs.map((t) => (
            <DropdownMenuRadioItem key={t.id} value={String(t.id)}>
              {trackName(t)}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        <DropdownMenuItem onSelect={() => void actions.openFiles(false, true)}>
          Add subtitle file…
        </DropdownMenuItem>
        {audio.length > 1 && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuLabel>Audio</DropdownMenuLabel>
            <DropdownMenuRadioGroup
              value={String(audio.find((t) => t.selected)?.id ?? "")}
              onValueChange={(id) => void actions.property("aid", Number(id))}
            >
              {audio.map((t) => (
                <DropdownMenuRadioItem key={t.id} value={String(t.id)}>
                  {trackName(t)}
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
