import { invoke, isTauri } from "@tauri-apps/api/core";
import { z } from "zod";

export function message(error: unknown) {
  const result = z.object({ message: z.string() }).safeParse(error);
  return result.success ? result.data.message : String(error);
}
const trigger = z.object({
  mode: z.int().min(0).max(2),
  source: z.int().min(1).max(2),
  falling: z.boolean(),
  level: z.number().min(-10).max(10),
});
const session = z.object({
  trigger: trigger.nullable(),
  owner: z.boolean(),
  recording: z.boolean(),
  generation: z.int().positive(),
  source: z.enum(["", "Simulated", "Device"]),
  player: z.boolean(),
  offline: z.boolean(),
});
export type Session = z.infer<typeof session>;
export async function bootstrap() {
  if (!isTauri()) throw Error("Open the desktop application to connect.");
  return session
    .extend({ first: z.boolean(), shutdownError: z.string().nullable() })
    .parse(await invoke("bootstrap"));
}
export async function connect(generation: number, simulator = false) {
  if (!isTauri()) throw new Error("Open the desktop application to connect.");
  return session.parse(await invoke("connect", { generation, simulator }));
}

const finite = z.number().finite();
export const times = [
  20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000, 200000,
  500000, 1000000,
];
const values = z.array(finite.nullable()).length(5).nullable();
// Zero pan is the midpoint, even when the only sample is before it.
export function scopePanMax(end: number, period: number, length: number) {
  return length === 1 ? 0 : end - period;
}

const frame = z
  .object({
    trigger,
    number: z.string().regex(/^\d+$/),
    raw: z.tuple([z.boolean(), z.boolean()]),
    spectra: z.tuple([z.boolean(), z.boolean()]),
    estimated: z.boolean(),
    unknown: z.boolean(),
    rate: finite.positive(),
    length: z.int().positive(),
    span: finite.positive(),
    total: finite.positive(),
    captureStart: finite.nonpositive(),
    history: z
      .object({
        duration: finite.positive().max(10_000_000),
        offset: finite.nonpositive(),
        receipt: z.boolean(),
      })
      .nullish(),
    pan: finite,
    hit: z.boolean(),
    values: z.array(values).length(2),
    continuity: z.string(),
    spectrum: z.boolean(),
    frequency: finite,
    peak: finite,
  })
  .refine((f) => {
    const dt = 1e6 / f.rate,
      end = f.captureStart + f.total;
    const tolerance = 1e-9 * Math.max(1, f.total);
    if (
      !Number.isFinite(dt) ||
      Math.abs(f.total - dt * f.length) > tolerance ||
      end <= 0
    )
      return false;
    if (f.history) {
      const { duration, offset } = f.history;
      return (
        !f.spectrum &&
        f.span >= 20000 &&
        f.span > f.total &&
        times.includes(f.span / 10) &&
        duration + tolerance >= f.total &&
        offset >= Math.min(0, f.span - duration) - tolerance &&
        Math.abs(f.pan - (end - f.span / 2 + offset)) <= tolerance
      );
    }
    return (
      f.pan >= f.captureStart - tolerance &&
      f.pan <=
        (f.spectrum ? end - dt / 2 : scopePanMax(end, dt, f.length)) +
          tolerance &&
      (f.spectrum ? f.span <= f.total + tolerance : times.includes(f.span / 10))
    );
  }, "Invalid time window");
const header = z.object({
  v: z.literal(1),
  basis: z.string(),
  received: z.string().regex(/^\d+$/).optional(),
  skipped: z.string().regex(/^\d+$/).optional(),
  awaiting: z.boolean().optional(),
  previous: z.boolean().optional(),
  owner: z.boolean(),
  ai: z.string(),
  rates: z.array(z.int().positive()),
  rate: z.int().nonnegative(),
  length: z.int().nonnegative(),
  pending: z.boolean(),
  status: z.string(),
  held: z.boolean(),
  frame: frame.nullable(),
  recording: z.boolean(),
  failure: z.string().nullable(),
  saved: z.array(z.object({ id: z.int(), frames: z.int(), seconds: finite })),
  player: z
    .object({ name: z.string(), index: z.int(), total: z.int() })
    .nullable(),
});
export type Status = z.infer<typeof header>;
export type Frame = z.infer<typeof frame>;
export type Packet = { status: Status; plots: Float32Array[] };
export function decode(data: ArrayBuffer): Packet {
  if (
    !(data instanceof ArrayBuffer) ||
    data.byteLength > 600000 ||
    data.byteLength < 4
  )
    throw Error("Invalid frame size");
  const view = new DataView(data);
  const size = view.getUint32(0, true);
  if (size > 65536) throw Error("Invalid metadata");
  const status = header.parse(
    JSON.parse(
      new TextDecoder("utf8", { fatal: true }).decode(
        new Uint8Array(data, 4, size),
      ),
    ),
  );
  if (status.player && status.frame?.history)
    throw Error("Unexpected replay history");
  let pos = 4 + size;
  const plots: Float32Array[] = [];
  if (status.frame)
    for (let i = 0; i < 4; i++) {
      const count = view.getUint32(pos, true);
      pos += 4;
      if (count > 16384 || pos + count * 8 > data.byteLength)
        throw Error("Invalid trace");
      const points = new Float32Array(count * 2);
      for (let j = 0; j < points.length; j++, pos += 4) {
        const value = view.getFloat32(pos, true);
        if (
          !Number.isFinite(value) ||
          (j % 2 === 0 &&
            (Math.abs(value) > 1 ||
              (j > 0 && Math.abs(value) < Math.abs(points[j - 2]))))
        )
          throw Error("Invalid point");
        points[j] = value;
      }
      plots.push(points);
    }
  if (pos !== data.byteLength) throw Error("Unexpected frame tail");
  return { status, plots };
}
export type Action =
  | { op: "rate"; basis: string; rate: number }
  | { op: "reclaim"; basis: string }
  | { op: "pause" | "resume" | "disconnect" | "record" | "play" | "live" }
  | { op: "seek"; number: number }
  | { op: "saved"; id: number };
export async function openFile(generation: number) {
  return session.nullable().parse(await invoke("open_file", { generation }));
}
export async function action(generation: number, action: Action) {
  return session.parse(await invoke("action", { generation, action }));
}
export type Viewport = {
  width: number;
  time_us: number;
  pan: number;
  level: number;
  source: number;
  falling: boolean;
  mode: number;
  spectrum: boolean;
};
export async function poll(generation: number, view: Viewport) {
  return decode(await invoke<ArrayBuffer>("poll", { generation, view }));
}
