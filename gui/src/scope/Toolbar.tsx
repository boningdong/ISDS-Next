import {
  clamp,
  edit,
  editedTrigger,
  initial,
  resetRate,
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
  if (!state || (state.player && !state.frame)) return;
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
  const requested = times[s.time],
    effective =
      s.spectrum && state?.frame?.spectrum ? state.frame.span / 10 : requested;
  const limited = Math.abs(effective - requested) > 1e-6;
  function time(v: number) {
    const time = clamp(v, 0, times.length - 1);
    // Rolling pan is measured from the live edge, short pan from the trigger.
    const rolling = (i: number) =>
      !s.spectrum &&
      !state?.player &&
      times[i] >= 2000 &&
      times[i] * 10 > (state?.frame?.total ?? 0);
    edit({ time, pan: rolling(time) === rolling(s.time) ? s.pan : 0 });
  }
  return (
    <div className="tools">
      <div className="timebase" role="group" aria-label="Timebase and reset">
        <label htmlFor="speed">Timebase</label>
        <input
          id="speed"
          type="range"
          min={0}
          max={times.length - 1}
          value={s.time}
          aria-valuetext={`${unit(requested)}/div`}
          onChange={(e) => time(+e.target.value)}
        />
        <button
          id="minus"
          aria-label="Decrease timebase"
          onClick={() => time(s.time - 1)}
        >
          −
        </button>
        <output
          id="time"
          htmlFor="speed"
          title={
            limited
              ? `Limited by frame · requested ${unit(requested)}/div`
              : undefined
          }
        >
          {unit(effective)}/div{limited ? " *" : ""}
        </output>
        <button
          id="plus"
          aria-label="Increase timebase"
          onClick={() => time(s.time + 1)}
        >
          +
        </button>
        <button
          id="reset"
          onClick={() => {
            edit(initial());
            const request = resetRate(state);
            if (request) void send(request);
          }}
        >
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
          disabled={!state || (!!state.player && !state.frame)}
          onClick={pause}
        >
          {state?.held ? "▶ Run" : "Ⅱ  Pause"}
        </button>
        <button
          id="single"
          className="box"
          disabled={!state || !!state.player || state.frame?.raw[s.source]}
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
  const { source, status, owner, recording } = useSession(),
    s = useView(),
    f = status?.frame;
  const held = editedTrigger(status, s);
  const miss =
    f && !status.player && !f.hit && status.status === "Running"
      ? f.raw[s.source]
        ? " · Trigger unavailable"
        : " · No trigger"
      : "";
  const facts = f && (
    <>
      <span>
        {f.unknown && "Shown request: "}
        {rate(f.rate)} &nbsp; {f.length / 1000} kSa
      </span>
      {f.estimated ? (
        <span>Estimated V ×1</span>
      ) : f.raw.every(Boolean) ? (
        <span>Raw ADC</span>
      ) : f.raw.some(Boolean) ? (
        <span>CH{f.raw.indexOf(true) + 1} raw ADC</span>
      ) : null}
      {f.unknown && <span>Nominal time</span>}
      {f.history && (
        <>
          <span>
            Rolling ·{" "}
            {f.history.receipt ? "Approx. receipt time" : "Sample time"}
          </span>
          <span>Gaps possible · Latest readings</span>
        </>
      )}
      {f.continuity !== "Continuous" && (
        <span>
          {f.continuity === "Breaks" ? "Known gap" : "Continuity unknown"}
        </span>
      )}
      {f.unknown && f.rate >= 4_000_000 && (
        <span className="gap-risk">
          {f.rate === 48_000_000
            ? "48 MSa/s: possible block gaps"
            : "Possible sample gaps"}
        </span>
      )}
      {!status.player &&
        source === "Device" &&
        (status.previous || status.awaiting) && (
          <span>
            {status.awaiting ? "Awaiting" : "Selected"}: {rate(status.rate)}
          </span>
        )}
    </>
  );
  return (
    <footer>
      <span id="status" data-playing={!!status && !status.held}>
        <i className="led" />
        {status?.player ? "Recorded" : source || "Disconnected"}
        {!status && recording && " · Recording"}
        {status &&
          ` · ${status.status}${miss}${status.pending ? " · Pending" : ""}${status.recording ? " · Recording" : ""}`}
        {source && (
          <span className="compact-role"> / {owner ? "Host" : "Attached"}</span>
        )}
      </span>
      {f &&
        (status.player ? (
          <div id="info">{facts}</div>
        ) : (
          <details id="info" key={status.basis.split(":")[0]}>
            <summary aria-description="Show session and capture progress">
              {facts}
              {source === "Device" && <span>Session</span>}
            </summary>
            <div className="progress">
              <span id="instance">Session {status.basis.split(":")[0]}</span>
              <span>Capture #{f.number}</span>
              <span>Received {status.received}</span>
              {source === "Device" && (
                <span>Skipped by display: {status.skipped}</span>
              )}
              <span>{f.length} samples/channel</span>
              <span>{f.hit ? "Triggered" : "No trigger"}</span>
            </div>
          </details>
        ))}
      {status && status.ai !== "0" && (
        <button onClick={() => send({ op: "reclaim", basis: status.basis })}>
          AI {status.ai} · Reclaim
        </button>
      )}
      {!status?.player && (
        <span className="push" id="summary" data-edited={!!held}>
          {held && (
            <span>{`Held: ${modes[held.mode]} CH${held.source} ${held.falling ? "Falling" : "Rising"} ${held.level.toFixed(2)} V`}</span>
          )}
          <span>
            {held && " Next: "}
            {modes[s.mode]} trigger &nbsp; CH{s.source + 1} &nbsp;{" "}
            {s.edge ? "Falling" : "Rising"} &nbsp; {(s.level / 10).toFixed(2)} V
          </span>
        </span>
      )}
    </footer>
  );
}
