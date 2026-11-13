import { z } from "zod";

export const subtitleFonts = [
  "Segoe UI Semibold",
  "Arial",
  "Consolas",
] as const;
export const subtitleColors = [
  { name: "White", value: "#FFFFFF" },
  { name: "Yellow", value: "#FFE066" },
  { name: "Green", value: "#A3E635" },
  { name: "Black", value: "#000000" },
] as const;

export const subtitleAppearanceSchema = z.object({
  font: z.enum(subtitleFonts).default("Segoe UI Semibold"),
  size: z.number().min(18).max(72).default(42),
  color: z.enum(subtitleColors.map((color) => color.value)).default("#FFFFFF"),
  outlineColor: z
    .enum(subtitleColors.map((color) => color.value))
    .default("#000000"),
  outlineSize: z.number().min(0).max(6).default(2),
  position: z.number().min(0).max(100).default(100),
});

export type SubtitleAppearance = z.infer<typeof subtitleAppearanceSchema>;
export const subtitleAppearanceKey = "subtitle-appearance";
export const defaultSubtitleAppearance = subtitleAppearanceSchema.parse({});

export function readSubtitleAppearance(): SubtitleAppearance {
  try {
    const stored = localStorage.getItem(subtitleAppearanceKey);
    return stored
      ? subtitleAppearanceSchema.parse(JSON.parse(stored))
      : defaultSubtitleAppearance;
  } catch {
    return defaultSubtitleAppearance;
  }
}

export function subtitleProperties(
  appearance: SubtitleAppearance,
): Record<string, string | number> {
  return {
    "sub-font": appearance.font,
    "sub-font-size": appearance.size,
    "sub-color": appearance.color,
    "sub-border-color": appearance.outlineColor,
    "sub-border-size": appearance.outlineSize,
    "sub-pos": appearance.position,
  };
}
