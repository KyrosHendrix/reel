import { z } from "zod";
import { playerSchema } from "./player-state";
import { subtitleAppearanceSchema, defaultSubtitleAppearance } from "./subtitle-appearance";

const trackType = z.enum(["audio", "sub"]);
export const actionSchema = z.discriminatedUnion("type", [
  z.object({ type: z.literal("open_files"), append: z.boolean(), subtitles: z.boolean() }),
  z.object({ type: z.literal("open_paths"), paths: z.array(z.string()), append: z.boolean() }),
  z.object({ type: z.literal("toggle_pause") }),
  z.object({ type: z.literal("seek_by"), delta: z.number() }),
  z.object({ type: z.literal("seek"), fraction: z.number(), exact: z.boolean() }),
  z.object({ type: z.literal("jump"), fraction: z.number() }),
  z.object({ type: z.literal("set_volume"), value: z.number() }),
  z.object({ type: z.literal("change_volume"), delta: z.number() }),
  z.object({ type: z.literal("set_speed"), value: z.number() }),
  z.object({ type: z.literal("step_speed"), direction: z.number() }),
  z.object({ type: z.literal("toggle_mute") }),
  z.object({ type: z.literal("previous") }),
  z.object({ type: z.literal("next") }),
  z.object({ type: z.literal("cycle_repeat") }),
  z.object({ type: z.literal("cycle_track"), track_type: trackType }),
  z.object({ type: z.literal("select_track"), track_type: trackType, id: z.number().nullable() }),
  z.object({ type: z.literal("select_queue"), index: z.number() }),
  z.object({ type: z.literal("remove_queue"), index: z.number() }),
  z.object({ type: z.literal("frame_step"), backwards: z.boolean() }),
  z.object({ type: z.literal("shift_subtitles"), delta: z.number() }),
  z.object({ type: z.literal("screenshot") }),
  z.object({ type: z.literal("set_subtitle_appearance"), value: subtitleAppearanceSchema }),
  z.object({ type: z.literal("set_subtitle_margin"), value: z.number() }),
  z.object({ type: z.literal("toggle_remaining") }),
]);
export type PlayerAction = z.infer<typeof actionSchema>;

export const viewSchema = z.object({
  revision: z.number().nonnegative(),
  state: playerSchema,
  preferences: z.object({
    volume: z.number(),
    remaining: z.boolean(),
    subtitleAppearance: subtitleAppearanceSchema,
  }),
});

export const initialView = viewSchema.parse({
  revision: 0,
  state: {},
  preferences: { volume: 100, remaining: false, subtitleAppearance: defaultSubtitleAppearance },
});
