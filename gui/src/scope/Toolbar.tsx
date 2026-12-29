import {
  clamp,
  edit,
  initial,
  send,
  times,
  unit,
  useSession,
  useView,
} from "./state";
import { modes } from "./Inspector";
import { rate } from "./state";
export function pause() {
  const state = useSession.getState().status;
  void send({ op: state?.player ? "play" : state?.held ? "resume" : "pause" });
}
export function Toolbar({
  expanded,
  toggle,
  record,
}: {
  expanded: boolean;
  toggle: () => void;
  record?: React.ReactNode;
}) {
  const s = useView(),
    state = useSession((x) => x.status);
  function time(v: number) {
    edit({ time: clamp(v, 0, 6), pan: 0 });
  }
  return (
    <div className="tools">
      <div className="timebase" role="group" aria-label="Timebase and reset">
        <label htmlFor="speed">Timebase</label>
        <input
          id="speed"
          type="range"
          min={0}
          max={6}
          value={s.time}
          onChange={(e) => time(+e.target.value)}
        />
        <button
          id="minus"
          aria-label="Decrease timebase"
          onClick={() => time(s.time - 1)}
        >
          −
        </button>
        <output id="time" htmlFor="speed">
          {unit(times[s.time])}/div
        </output>
        <button
          id="plus"
          aria-label="Increase timebase"
          onClick={() => time(s.time + 1)}
        >
          +
        </button>
        <button id="reset" onClick={() => edit(initial())}>
          Reset
        </button>
        <i className="rule" />
      </div>
      <div className="analysis" role="group" aria-label="Waveform analysis">
        <button
          id="cursor"
          aria-pressed={s.cursor}
          onClick={() => edit({ cursor: !s.cursor })}
        >
          Cursors
        </button>
        <button
          id="overlay"
          aria-pressed={s.overlay}
          onClick={() => edit({ overlay: !s.overlay })}
        >
          Overlay
        </button>
      </div>
      <div className="view" role="group" aria-label="Plot view">
        <button
          id="grid"
          aria-pressed={s.grid}
          onClick={() => edit({ grid: !s.grid })}
        >
          Grid
        </button>
        <button id="expand" onClick={toggle}>
          {expanded ? "Restore" : "Expand ⛶"}
        </button>
      </div>
      <div className="capture" role="group" aria-label="Capture">
        <button
          id="pause"
          className="primary"
          disabled={!state}
          onClick={pause}
        >
          {state?.held ? "▶ Run" : "Ⅱ  Pause"}
        </button>
        <button
          id="single"
          className="box"
          disabled={!state || !!state.player || state.frame?.raw}
          onClick={() => {
            edit({ mode: 2 });
            void send({ op: "resume" });
          }}
        >
          Single
        </button>
        {record}
      </div>
    </div>
  );
}
export function Footer() {
  const { source, status } = useSession(),
    s = useView(),
    f = status?.frame;
  return (
    <footer>
      <span id="status" data-playing={!!status && !status.held}>
        <i className="led" />
        {status?.player ? "Recorded" : source || "Disconnected"}
        {status &&
          ` · ${status.status}${status.pending ? " · Pending" : ""}${status.recording ? " · Recording" : ""}`}
      </span>
      {f && (
        <span id="info">
          {rate(f.rate)} &nbsp; {f.length / 1000} kSa
          {f.estimated ? " · Estimated V ×1" : f.raw ? " · Raw ADC" : ""}
          {f.unknown ? " · Nominal time" : ""}
          {f.continuity !== "Continuous" ? " · Continuity unknown" : ""}
        </span>
      )}
      {status && status.ai !== "0" && (
        <button onClick={() => send({ op: "reclaim", basis: status.basis })}>
          AI {status.ai} · Reclaim
        </button>
      )}
      <span className="push" id="summary">
        {modes[s.mode]} trigger &nbsp; CH{s.source + 1} &nbsp;{" "}
        {s.edge ? "Falling" : "Rising"} &nbsp; {(s.level / 10).toFixed(2)} V
      </span>
    </footer>
  );
}
