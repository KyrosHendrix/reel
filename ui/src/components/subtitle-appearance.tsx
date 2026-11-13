import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { PopoverClose, PopoverContent } from "@/components/ui/popover";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Slider } from "@/components/ui/slider";
import {
  defaultSubtitleAppearance,
  subtitleColors,
  subtitleFonts,
  type SubtitleAppearance as Appearance,
} from "@/lib/subtitle-appearance";

export function SubtitleAppearance({
  value,
  onChange,
  onClose,
}: {
  value: Appearance;
  onChange: (value: Appearance) => void;
  onClose: () => void;
}) {
  return (
    <PopoverContent
      aria-labelledby="subtitle-appearance-title"
      aria-describedby="subtitle-appearance-description"
      className="max-h-(--radix-popover-content-available-height) overflow-y-auto text-xs"
      onCloseAutoFocus={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <header className="mb-3 flex items-center justify-between gap-2">
        <h2
          id="subtitle-appearance-title"
          className="text-[13px] font-semibold"
        >
          Subtitle appearance
        </h2>
        <PopoverClose asChild>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Close subtitle appearance"
            className="-mr-1 text-muted-foreground active:scale-[0.97]"
          >
            <X />
          </Button>
        </PopoverClose>
      </header>
      <div className="grid gap-3">
        <div className="grid grid-cols-[64px_1fr] items-center gap-3">
          <span id="subtitle-font-label" className="text-muted-foreground">
            Font
          </span>
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <Button
                variant="outline"
                size="xs"
                className="h-7 justify-between px-2 text-xs"
                aria-labelledby="subtitle-font-label subtitle-font-value"
              >
                <span id="subtitle-font-value" className="truncate">
                  {value.font}
                </span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuRadioGroup value={value.font}>
                {subtitleFonts.map((font) => (
                  <DropdownMenuRadioItem
                    key={font}
                    value={font}
                    onSelect={() => onChange({ ...value, font })}
                  >
                    {font}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        {(
          [
            {
              key: "size",
              label: "Size",
              accessibleLabel: "Text size",
              min: 18,
              max: 72,
              step: 1,
            },
            {
              key: "outlineSize",
              label: "Outline",
              accessibleLabel: "Outline thickness",
              min: 0,
              max: 6,
              step: 0.5,
            },
            {
              key: "position",
              label: "Position",
              accessibleLabel: "Vertical position",
              min: 0,
              max: 100,
              step: 1,
            },
          ] as const
        ).map(({ key, label, accessibleLabel, min, max, step }) => (
          <div
            key={key}
            className="grid min-h-6 grid-cols-[64px_1fr_30px] items-center gap-3"
          >
            <span className="text-muted-foreground">{label}</span>
            <Slider
              aria-label={accessibleLabel}
              aria-valuetext={`${value[key]} ${key === "position" ? "percent, 100 is bottom" : "scaled pixels"}`}
              min={min}
              max={max}
              step={step}
              value={[value[key]]}
              className="py-2 [&_[data-slot=slider-thumb]]:size-3 [&_[data-slot=slider-track]]:h-1"
              onValueChange={([next]) => onChange({ ...value, [key]: next })}
            />
            <output className="text-right text-muted-foreground tabular-nums">
              {value[key]}
              {key === "position" ? "%" : ""}
            </output>
          </div>
        ))}
        {(
          [
            ["color", "Text color"],
            ["outlineColor", "Outline color"],
          ] as const
        ).map(([key, label]) => (
          <div
            key={key}
            role="group"
            aria-label={label}
            className="grid grid-cols-[64px_1fr] items-center gap-3"
          >
            <span className="text-muted-foreground">
              {label === "Text color" ? "Text" : "Border"}
            </span>
            <div className="flex gap-2">
              {subtitleColors.map(({ name, value: color }) => (
                <Button
                  key={color}
                  variant="ghost"
                  size="icon-xs"
                  aria-label={`${label}: ${name}`}
                  aria-pressed={value[key] === color}
                  title={name}
                  className="rounded-full p-0.5 ring-offset-2 ring-offset-[#242428] transition-transform aria-pressed:ring-1 aria-pressed:ring-white/75 active:scale-[0.97]"
                  onClick={() => onChange({ ...value, [key]: color })}
                >
                  <span
                    aria-hidden="true"
                    className="size-4 rounded-full border border-white/25"
                    style={{ backgroundColor: color }}
                  />
                </Button>
              ))}
            </div>
          </div>
        ))}
      </div>
      <footer className="mt-3 flex items-center justify-between border-t pt-2.5">
        <p
          id="subtitle-appearance-description"
          className="text-[11px] text-muted-foreground"
          title="Applies to SRT and other text subtitles. Styled ASS and image subtitles may retain their original appearance."
        >
          Saved automatically
        </p>
        <Button
          variant="ghost"
          size="xs"
          aria-label="Reset to defaults"
          className="-mr-1 text-[11px] text-muted-foreground active:scale-[0.97]"
          onClick={() => onChange(defaultSubtitleAppearance)}
        >
          Reset
        </Button>
      </footer>
    </PopoverContent>
  );
}
