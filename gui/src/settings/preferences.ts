import { z } from "zod";
import { create } from "zustand";
import { themes } from "./colors";

export const styles = { lab: "Lab", cyber: "Cyberpunk", space: "Space Age" };
export type Look = keyof typeof styles;
export type Palette = keyof typeof themes;
export const matched: Record<Look, Palette> = {
  lab: "tungsten",
  cyber: "arc",
  space: "orbit",
};
export const metrics = ["Vpp", "Freq", "RMS", "Mean", "Period"] as const;
const color = z.string().regex(/^#[a-f\d]{6}$/i);
const int = (max: number, min = 0) => z.int().min(min).max(max);
const fields = {
  palette: z.enum(["paper", "silver", "orbit", "arc", "tungsten", "graphite"]),
  color0: color,
  color1: color,
  glass: z.boolean(),
  weight: z.number().min(0.8).max(4),
  glow: int(100),
  panelGlow: int(100),
  intensity: int(60),
  pattern: int(2),
  style: int(3),
  spacing: int(1),
  type: int(1),
  corner: int(3),
  columns: int(3, 1),
  inset: int(48),
  textSize: int(15, 10),
  rowGap: int(12, 1),
  opacity: int(100, 25),
  blur: int(24),
  labelIcons: z.boolean(),
  visible: z
    .array(z.boolean())
    .length(5)
    .refine((v) => v.some(Boolean)),
};
const schema = z.object(fields);
export type Preferences = z.infer<typeof schema>;
export function measurements(look: Look) {
  return {
    corner: 0,
    columns: 2,
    inset: 16,
    textSize: 14,
    rowGap: 6,
    opacity: look === "cyber" ? 80 : 85,
    blur: 4,
    labelIcons: true,
    visible: [true, true, true, true, false],
  };
}
export function palette(id: Palette) {
  return { palette: id, color0: themes[id].a, color1: themes[id].b };
}
export function appearance(look: Look) {
  return {
    ...palette(matched[look]),
    glass: look === "cyber",
    weight: 2,
    glow: 25,
    panelGlow: 35,
    intensity: 18,
    pattern: 0,
    style: 1,
    spacing: 0,
    type: 0,
  };
}
export function restore(input: unknown) {
  const raw = z
    .object({
      look: z.enum(["space", "lab", "cyber"]).catch("space"),
      profiles: z.record(z.string(), z.unknown()).catch({}),
    })
    .parse(input ?? {});
  function profile(look: Look): Preferences {
    const data = z
      .record(z.string(), z.unknown())
      .catch({})
      .parse(raw.profiles[look]);
    const valid = Object.fromEntries(
      Object.entries(fields)
        .filter(([key, field]) => field.safeParse(data[key]).success)
        .map(([key]) => [key, data[key]]),
    );
    return schema.parse({
      ...appearance(look),
      ...measurements(look),
      ...valid,
    });
  }
  return {
    look: raw.look,
    profiles: {
      space: profile("space"),
      lab: profile("lab"),
      cyber: profile("cyber"),
    },
  };
}
const key = "isds-desktop-v1";
function load() {
  try {
    return restore(JSON.parse(localStorage.getItem(key) ?? "{}"));
  } catch {
    return restore({});
  }
}
export const useDesign = create(() => ({ ...load(), unsaved: false }));
export function edit(change: Partial<Preferences> | Look) {
  const { look, profiles } = useDesign.getState();
  const next =
    typeof change === "string"
      ? { look: change, profiles }
      : {
          look,
          profiles: {
            ...profiles,
            [look]: schema.parse({ ...profiles[look], ...change }),
          },
        };
  let unsaved = false;
  try {
    localStorage.setItem(key, JSON.stringify(next));
  } catch {
    unsaved = true;
  }
  useDesign.setState({ ...next, unsaved });
}
export function apply(look: Look, p: Preferences) {
  const { mode, name, ...tokens } = themes[p.palette];
  const body = document.body;
  Object.assign(body.dataset, {
    look,
    mode,
    theme: p.palette,
    finish: p.glass ? "glass" : "flat",
    control: ["inline", "paired", "rail", "step"][p.style],
  });
  body.classList.toggle("paired", p.style === 1);
  body.classList.toggle("tight", !!p.spacing);
  body.style.colorScheme = mode;
  body.setAttribute("data-palette-name", name);
  for (const [k, v] of Object.entries({
    ...tokens,
    a: p.color0,
    b: p.color1,
    mono: p.type ? "Figtree,sans-serif" : "Plex,monospace",
    "panel-glow": String(p.panelGlow / 100),
  }))
    body.style.setProperty("--" + k, v);
}
