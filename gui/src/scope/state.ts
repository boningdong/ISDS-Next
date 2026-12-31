import { create } from "zustand";
import {
  action,
  bootstrap,
  type Session,
  connect,
  message,
  poll,
  times,
  openFile,
  type Packet,
  type Status,
  type Action,
} from "../backend/session";
export { times };
export const volts = [0.2, 0.5, 1, 2, 5];
export const unit = (n: number) =>
  Math.abs(n) >= 1e6
    ? +(n / 1e6).toFixed(6) + " s"
    : Math.abs(n) >= 1000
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

export function editedTrigger(status: Status | null | undefined, view: View) {
  const held = status?.held && !status.player ? status.frame?.trigger : null;
  return held &&
    (held.mode !== view.mode ||
      held.source !== view.source + 1 ||
      held.falling !== !!view.edge ||
      held.level !== view.level / 10)
    ? held
    : null;
}
export const useView = create(initial);
export const edit = useView.setState;
export function resetRate(
  state: Pick<
    Status,
    "player" | "pending" | "ai" | "rates" | "rate" | "basis"
  > | null,
): Action | undefined {
  const rate = 1_000_000;
  if (
    state &&
    !state.player &&
    !state.pending &&
    state.ai === "0" &&
    state.rate !== rate &&
    state.rates.includes(rate)
  )
    return { op: "rate", basis: state.basis, rate };
}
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
  offline: false,
  source: "",
  owner: false,
  recording: false,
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
let token = 0;
function restore(info: Session, interrupted = "") {
  token = info.generation;
  generation++;
  packet = undefined;
  if (info.trigger) {
    const { mode, source, falling, level } = info.trigger;
    edit({
      mode,
      source: source - 1,
      edge: Number(falling),
      level: Math.round(level * 10),
    });
  }
  update({
    source: info.source,
    owner: info.owner,
    recording: info.recording,
    offline: info.offline,
    connected: !interrupted && (!!info.source || info.player),
    status: null,
    error: interrupted,
  });
}
export async function initialize() {
  update({ busy: true });
  try {
    const info = await bootstrap();
    restore(info, info.shutdownError ?? "");
    if (info.first && !info.source && !info.player) {
      if (info.offline) await open();
      else await start();
    }
  } catch (e) {
    update({ error: message(e) });
  } finally {
    update({ busy: false });
  }
}
async function start(simulator = false) {
  update({ busy: true, error: "" });
  try {
    restore(await connect(token, simulator));
  } catch (e) {
    update({ error: message(e) });
  } finally {
    update({ busy: false });
  }
}
export async function open() {
  const before = token;
  try {
    const info = await openFile(before);
    if (info && token === before) restore(info);
  } catch (e) {
    if (token === before) update({ error: message(e) });
  }
}
export async function send(command: Action) {
  const before = token;
  if (!before || useSession.getState().busy) return false;
  const closing = command.op === "disconnect";
  const { source, owner } = useSession.getState();
  if (
    closing &&
    source &&
    !confirm(
      owner
        ? "Disconnect? Hosting will end for all clients and any active recording will stop."
        : "Disconnect? Any local recording will stop. The host will keep running.",
    )
  )
    return false;
  generation++;
  if (closing) update({ busy: true });
  try {
    const info = await action(before, command);
    if (before !== token) return false;
    if (info.generation !== token) restore(info);
    return true;
  } catch (e) {
    if (before === token) {
      if (closing) await reconcile();
      update({ error: message(e) });
    }
    return false;
  } finally {
    if (closing) update({ busy: false });
  }
}
async function reconcile(error = "") {
  const id = generation;
  update({ busy: true });
  try {
    const info = await bootstrap();
    if (id === generation) restore(info, info.shutdownError ?? error);
  } catch (e) {
    update({ error: message(e), connected: false });
  } finally {
    update({ busy: false });
  }
}
export async function recover() {
  if (!useSession.getState().busy) await reconcile();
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
    if (!stopped) paint();
  });
  resize.observe(canvas);
  window.addEventListener("resize", paint);
  const unsubscribe = useView.subscribe((view, before) => {
    // These two switches only change the local projection. Draw the retained
    // samples immediately even when a native pull is still outstanding.
    if (view.cursor !== before.cursor || view.overlay !== before.overlay) {
      paint();
      return;
    }
    dirty = true;
  });
  // WebKit can stop delivering animation callbacks even while visible.
  // Whichever callback fires first cancels the other before pulling.
  let timer = 0,
    animation = 0,
    pending = false;
  function schedule() {
    clearTimeout(timer);
    cancelAnimationFrame(animation);
    if (stopped || pending) return;
    timer = window.setTimeout(
      () => next(performance.now()),
      !document.hidden || useSession.getState().status?.status === "Opening"
        ? 35
        : 250,
    );
    if (!document.hidden) animation = requestAnimationFrame(next);
  }
  document.addEventListener("visibilitychange", schedule);
  async function next(now: number) {
    if (stopped || pending) return;
    clearTimeout(timer);
    cancelAnimationFrame(animation);
    pending = true;
    const id = generation;
    const s = useView.getState();
    if (useSession.getState().connected && now - previous >= 30) {
      previous = now;
      try {
        const result = await poll(token, {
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
              k === "number" ||
              k === "received" ||
              k === "values" ||
              k === "captureStart" ||
              k === "duration" ||
              k === "peak"
                ? undefined
                : v,
            );
          if (
            comparable(old) !== comparable(result.status) ||
            (now - lastReading >= 120 &&
              old?.frame?.number !== result.status.frame?.number)
          ) {
            update({
              status: result.status,
              owner: result.status.owner,
              recording: result.status.recording,
            });
            lastReading = now;
          }
          dirty = true;
        }
      } catch (e) {
        if (id === generation && !stopped) {
          packet = undefined;
          await reconcile(message(e));
          dirty = true;
        }
      }
    }
    if (stopped) return;
    if (dirty) {
      paint();
      dirty = false;
    }
    pending = false;
    schedule();
  }
  schedule();
  return () => {
    stopped = true;
    document.removeEventListener("visibilitychange", schedule);
    schedule();
    resize.disconnect();
    window.removeEventListener("resize", paint);
    unsubscribe();
  };
}
