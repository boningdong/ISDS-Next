import { create } from "zustand";
import {
  action,
  connect,
  message,
  poll,
  openFile,
  type Packet,
  type Status,
  type Action,
} from "../backend/session";
export const times = [20, 50, 100, 200, 500, 1000, 1500],
  volts = [0.2, 0.5, 1, 2, 5];
export const unit = (n: number) =>
  Math.abs(n) >= 1000
    ? +(n / 1000).toFixed(3) + " ms"
    : n
      ? +n.toPrecision(4) + " µs"
      : "0 s";
export const rate = (n: number) =>
  n >= 1e6 ? n / 1e6 + " MSa/s" : n / 1000 + " kSa/s";
export const clamp = (v: number, min: number, max: number) =>
  Math.max(min, Math.min(v, max));
export const initial = () => ({
  time: 3,
  level: 5,
  source: 0,
  edge: 0,
  enabled: [true, true],
  scale: [2, 2],
  pos: [0, 0],
  mode: 0,
  grid: true,
  overlay: false,
  cursor: false,
  points: [0.35, 0.65],
  pan: 0,
  spectrum: false,
});
export type View = ReturnType<typeof initial>;
export const useView = create(initial);
export const edit = useView.setState;
export function channel(
  field: "enabled" | "scale" | "pos" | "points",
  i: number,
  value: number | boolean,
) {
  const array = [...useView.getState()[field]];
  array[i] = value;
  edit({ [field]: array });
}
export const useSession = create(() => ({
  source: "",
  error: "",
  status: null as Status | null,
  connected: false,
  busy: false,
}));
const update = useSession.setState;
let generation = 0;
let packet: Packet | undefined;
export function current() {
  return packet;
}
export async function start(simulator = false) {
  if (useSession.getState().busy) return;
  update({ busy: true, error: "" });
  try {
    await connect(simulator);
    generation++;
    packet = undefined;
    update({
      source: simulator ? "Simulated" : "Device",
      connected: true,
      status: null,
    });
  } catch (e) {
    update({ error: message(e) });
  } finally {
    update({ busy: false });
  }
}
export async function open() {
  try {
    if (await openFile()) {
      generation++;
      packet = undefined;
      update({ connected: true, error: "", status: null });
    }
  } catch (e) {
    update({ error: message(e) });
  }
}
export async function send(command: Action) {
  generation++;
  try {
    if (command.op === "disconnect") {
      packet = undefined;
      update({
        connected: false,
        status: null,
        source: "",
        busy: true,
        error: "",
      });
    }
    await action(command);
    if (command.op === "live" || command.op === "saved") {
      generation++;
      packet = undefined;
      update({ status: null });
    }
    return true;
  } catch (e) {
    update({ error: message(e) });
    return false;
  } finally {
    if (command.op === "disconnect") update({ busy: false });
  }
}
export async function retry(simulator = false) {
  const { busy, source } = useSession.getState();
  if (busy) return;
  if (source && !(await send({ op: "disconnect" }))) return;
  await start(simulator);
}
export function subscribe(canvas: HTMLCanvasElement, paint: () => void) {
  let stopped = false,
    previous = 0,
    dirty = true,
    lastReading = 0;
  const resize = new ResizeObserver(() => {
    dirty = true;
  });
  resize.observe(canvas);
  const unsubscribe = useView.subscribe(() => {
    dirty = true;
  });
  async function next(now: number) {
    if (stopped) return;
    const id = generation;
    const s = useView.getState();
    if (useSession.getState().connected && now - previous >= 30) {
      previous = now;
      try {
        const result = await poll({
          width: clamp(canvas.clientWidth, 1, 4096),
          time_us: times[s.time],
          pan: s.pan,
          level: s.level / 10,
          source: s.source + 1,
          falling: !!s.edge,
          mode: s.mode,
          spectrum: s.spectrum,
        });
        if (id === generation && !stopped && s === useView.getState()) {
          packet = result;
          const old = useSession.getState().status;
          const comparable = (status: Status | null) =>
            JSON.stringify(status, (k, v) =>
              k === "number" || k === "values" || k === "start" || k === "peak"
                ? undefined
                : v,
            );
          if (
            comparable(old) !== comparable(result.status) ||
            (now - lastReading >= 120 &&
              old?.frame?.number !== result.status.frame?.number)
          ) {
            update({ status: result.status });
            lastReading = now;
          }
          dirty = true;
        }
      } catch (e) {
        if (id === generation) {
          packet = undefined;
          update({ error: message(e), connected: false, status: null });
          dirty = true;
        }
      }
    }
    if (stopped) return;
    if (dirty) {
      paint();
      dirty = false;
    }
    requestAnimationFrame(next);
  }
  requestAnimationFrame(next);
  return () => {
    stopped = true;
    resize.disconnect();
    unsubscribe();
  };
}
