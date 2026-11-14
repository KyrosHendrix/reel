import { useEffect, useRef, useState } from "react";
import { Captions } from "lucide-react";
import { SubtitleAppearance } from "@/components/subtitle-appearance";
import { Button } from "@/components/ui/button";
import { Popover, PopoverAnchor } from "@/components/ui/popover";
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
  subtitleAppearance,
  onOpenChange,
}: Pick<
  ReturnType<typeof usePlayer>,
  "state" | "actions" | "subtitleAppearance"
> & {
  onOpenChange: (open: boolean) => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [appearanceOpen, setAppearanceOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const openingAppearance = useRef(false);
  useEffect(() => {
    onOpenChange(menuOpen || appearanceOpen);
  }, [menuOpen, appearanceOpen, onOpenChange]);
  const subs = state["track-list"].filter((t) => t.type === "sub");
  const audio = state["track-list"].filter((t) => t.type === "audio");
  return (
    <Popover open={appearanceOpen} onOpenChange={setAppearanceOpen}>
      <DropdownMenu modal={false} open={menuOpen} onOpenChange={setMenuOpen}>
        <PopoverAnchor asChild>
          <DropdownMenuTrigger asChild>
            <Button
              ref={trigger}
              variant="ghost"
              size="icon-sm"
              aria-label="Subtitles and audio"
            >
              <Captions />
            </Button>
          </DropdownMenuTrigger>
        </PopoverAnchor>
        <DropdownMenuContent
          side="top"
          align="end"
          className="max-h-[60vh] overflow-y-auto"
          onCloseAutoFocus={(event) => {
            if (openingAppearance.current) {
              event.preventDefault();
              openingAppearance.current = false;
              setAppearanceOpen(true);
            }
          }}
        >
          <DropdownMenuLabel>Subtitles</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={String(subs.find((t) => t.selected)?.id ?? "no")}
            onValueChange={(id) =>
              void actions({ type: "select_track", track_type: "sub", id: id === "no" ? null : Number(id) })
            }
          >
            <DropdownMenuRadioItem value="no">Off</DropdownMenuRadioItem>
            {subs.map((t) => (
              <DropdownMenuRadioItem key={t.id} value={String(t.id)}>
                {trackName(t)}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
          <DropdownMenuItem
            onSelect={() => void actions({ type: "open_files", append: false, subtitles: true })}
          >
            Add subtitle file…
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => {
              openingAppearance.current = true;
              setMenuOpen(false);
            }}
          >
            Appearance…
          </DropdownMenuItem>
          {audio.length > 1 && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuLabel>Audio</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={String(audio.find((t) => t.selected)?.id ?? "")}
                onValueChange={(id) => void actions({ type: "select_track", track_type: "audio", id: Number(id) })}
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
      <SubtitleAppearance
        value={subtitleAppearance}
        onChange={(value) => void actions({ type: "set_subtitle_appearance", value })}
        onClose={() => trigger.current?.focus()}
      />
    </Popover>
  );
}
