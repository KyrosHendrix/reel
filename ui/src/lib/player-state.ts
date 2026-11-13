import { z } from "zod";

export const trackSchema = z.object({
  id: z.number(),
  type: z.enum(["audio", "video", "sub"]),
  title: z.string().optional(),
  lang: z.string().optional(),
  selected: z.boolean().optional(),
});
export const playerSchema = z.object({
  path: z.string().nullable().catch(null),
  "media-title": z.string().catch(""),
  duration: z.number().nonnegative().catch(0),
  "time-pos": z.number().nonnegative().catch(0),
  "demuxer-cache-time": z.number().nonnegative().catch(0),
  pause: z.boolean().catch(true),
  "idle-active": z.boolean().catch(true),
  volume: z.number().catch(100),
  mute: z.boolean().catch(false),
  speed: z.number().positive().catch(1),
  "track-list": z.array(trackSchema).catch([]),
  "chapter-list": z
    .array(z.object({ time: z.number(), title: z.string().optional() }))
    .catch([]),
  playlist: z
    .array(
      z.object({
        id: z.number(),
        filename: z.string(),
        title: z.string().optional(),
        current: z.boolean().optional(),
      }),
    )
    .catch([]),
  "loop-file": z.union([z.string(), z.number(), z.boolean()]).catch("no"),
  "loop-playlist": z.union([z.string(), z.number(), z.boolean()]).catch("no"),
  seeking: z.boolean().catch(false),
  "paused-for-cache": z.boolean().catch(false),
  "video-params": z
    .object({ dw: z.number().positive(), dh: z.number().positive() })
    .nullable()
    .catch(null),
});
export type PlayerState = z.infer<typeof playerSchema>;
export const mpvEventSchema = z.object({
  event: z.string(),
  name: z.string().optional(),
  data: z.unknown().optional(),
  reason: z.string().optional(),
});

export function applyProperty(
  state: PlayerState,
  name: string,
  value: unknown,
): PlayerState {
  const key = playerSchema.keyof().safeParse(name);
  if (!key.success) return state;
  return { ...state, [key.data]: playerSchema.shape[key.data].parse(value) };
}

export function clock(seconds: number): string {
  const t = Math.max(0, Math.floor(seconds || 0));
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const sec = String(t % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}

export function fileName(path: string): string {
  const name = path.split(/[\\/]/).pop() || path;
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

export function trackName(track: z.infer<typeof trackSchema>): string {
  if (track.title) return track.title;
  try {
    if (track.lang)
      return (
        new Intl.DisplayNames(["en"], { type: "language" }).of(track.lang) ||
        track.lang
      );
  } catch {
    /* mpv may supply nonstandard language codes. */
  }
  return track.lang || `Track ${track.id}`;
}

export function repeats(value: PlayerState["loop-file"]): boolean {
  return Boolean(value) && value !== "no";
}

export function shouldRemember(state: PlayerState): boolean {
  return (
    state.duration >= 120 &&
    state["time-pos"] >= 10 &&
    state["time-pos"] <= state.duration - 10
  );
}

export const speeds = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
export const subtitleExtensions = [
  "srt",
  "ass",
  "ssa",
  "vtt",
  "sub",
  "sup",
  "idx",
];
export const mediaFilters = [
  {
    name: "Media",
    extensions: [
      "mp4",
      "mkv",
      "webm",
      "mov",
      "avi",
      "m4v",
      "ts",
      "flv",
      "wmv",
      "mpg",
      "mpeg",
      "mp3",
      "flac",
      "m4a",
      "ogg",
      "opus",
      "wav",
      "aac",
      "wma",
    ],
  },
  { name: "All files", extensions: ["*"] },
];
