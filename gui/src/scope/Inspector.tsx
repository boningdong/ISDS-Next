import { useRef } from "react";
import { Face, Icon, variables, position } from "../shared/Controls";
import { icons } from "../shared/icons";
import { useDesign } from "../settings/preferences";
import {
  channel,
  clamp,
  edit,
  rate,
  send,
  useSession,
  useView,
  volts,
} from "./state";

type DialProps = {
  label: string;
  value: number;
  min: number;
  max: number;
  text: string;
  unit: string;
  change: (value: number) => void;
  big?: boolean;
};
function Dial({ label, value, min, max, text, unit, change, big }: DialProps) {
  const start = useRef([0, 0]),
    look = useDesign((d) => d.look);
  const update = (v: number) => change(clamp(v, min, max)),
    fraction = (value - min) / (max - min),
    reading = text + " " + unit;
  return (
    <>
      <div
        className={"dial" + (big ? " big" : "")}
        data-look={look}
        style={position(fraction)}
        role="slider"
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={reading}
        tabIndex={0}
        onPointerDown={(e) => {
          if (e.button !== 0 || !e.isPrimary) return;
          start.current = [e.clientY, value];
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerCancel={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId))
            e.currentTarget.releasePointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId))
            update(
              start.current[1] +
                Math.round(
                  (start.current[0] - e.clientY) / (max - min > 10 ? 5 : 18),
                ),
            );
        }}
        onKeyDown={(e) => {
          const v = (
            {
              Home: min,
              End: max,
              ArrowRight: value + 1,
              ArrowUp: value + 1,
              ArrowLeft: value - 1,
              ArrowDown: value - 1,
            } as Record<string, number>
          )[e.key];
          if (typeof v === "number") {
            e.preventDefault();
            update(v);
          }
        }}
      >
        <Face stepped={max - min === 4} />
      </div>
      <input
        type="range"
        className="rail"
        min={min}
        max={max}
        value={value}
        aria-label={label}
        onChange={(e) => update(+e.target.value)}
      />
      <div className="meter">
        <button
          aria-label={"Decrease " + label}
          onClick={() => update(value - 1)}
        >
          −
        </button>
        <output className={reading.length > 8 ? "long" : ""}>
          <span className="reading">
            <span>{text}</span> {unit}
          </span>
        </output>
        <button
          aria-label={"Increase " + label}
          onClick={() => update(value + 1)}
        >
          +
        </button>
      </div>
    </>
  );
}
export const modes = ["Auto", "Normal", "Single"];
export function Inspector() {
  const s = useView(),
    state = useSession((x) => x.status),
    look = useDesign((d) => d.look);
  const frame = state?.frame;
  return (
    <aside>
      <section>
        <h3>
          <Icon path={icons.acquisition} />
          Acquisition
        </h3>
        <label className="row">
          <span className="caption">
            <Icon path={icons.rate} />
            Sample rate
          </span>
          <select
            id="rate"
            disabled={
              !state ||
              !!state.player ||
              state.pending ||
              state.ai !== "0" ||
              state.rates.length <= 1
            }
            value={state?.rate ?? ""}
            onChange={(e) =>
              state &&
              send({ op: "rate", basis: state.basis, rate: +e.target.value })
            }
          >
            {state?.player && !state.rate && <option value={0}>—</option>}
            {(state?.player
              ? state.rate
                ? [state.rate]
                : []
              : state?.rates
            )?.map((r) => (
              <option key={r} value={r}>
                {rate(r)}
              </option>
            ))}
          </select>
        </label>
        <div className="row">
          <span className="caption">
            <Icon path={icons.length} />
            Record length
          </span>
          <span className="num" id="length">
            {state?.length ? state.length / 1000 + " kSa" : "—"}
          </span>
        </div>
      </section>
      <section
        inert={!!state?.player || frame?.raw[s.source]}
        title={
          state?.player || frame?.raw[s.source]
            ? "Trigger requires live voltage data"
            : undefined
        }
      >
        <h3>
          <Icon path={icons.trigger} />
          Trigger
        </h3>
        <div className="row">
          <div className="stack">
            <div id="trigger">
              <div id="levelLabel">
                <Icon path={icons.level} />
                Level
              </div>
              <Dial
                label="Trigger level"
                big
                value={s.level}
                min={-100}
                max={100}
                unit="V"
                text={(s.level / 10).toFixed(2)}
                change={(level) => edit({ level })}
              />
            </div>
          </div>
          <div className="stack">
            <select
              aria-label="Trigger mode"
              value={s.mode}
              onChange={(e) => edit({ mode: +e.target.value })}
            >
              {modes.map((name, i) => (
                <option key={name} value={i}>
                  {name}
                </option>
              ))}
            </select>
            <div className="group" id="source">
              {[0, 1].map((i) => (
                <button
                  key={i}
                  aria-pressed={i === s.source}
                  onClick={() => edit({ source: i })}
                >
                  CH{i + 1}
                </button>
              ))}
            </div>
            <div className="group" id="edge">
              {["Rising", "Falling"].map((name, i) => (
                <button
                  key={i}
                  aria-label={name}
                  aria-pressed={i === s.edge}
                  onClick={() => edit({ edge: i })}
                >
                  <Icon path={i ? icons.falling : icons.rising} />
                </button>
              ))}
            </div>
          </div>
        </div>
      </section>
      {[0, 1].map((i) => (
        <section
          key={i}
          style={variables({ "--mark": i ? "var(--b)" : "var(--a)" })}
        >
          <div className="row">
            <button
              className="key"
              aria-pressed={s.enabled[i]}
              onClick={() => channel("enabled", i, !s.enabled[i])}
            >
              CH{i + 1}
              <Icon path={i ? icons.pulse : icons.sine} />
            </button>
            <div
              className="group"
              title="Coupling is not adjustable through this session"
            >
              <button disabled>DC</button>
              <button disabled>AC</button>
            </div>
          </div>
          <div className="knobs">
            <div className="knob">
              <span className="label">
                <Icon path={icons.scale} />
                {look === "cyber" ? "Scale" : "V/div"}
              </span>
              <Dial
                label={`CH${i + 1} ${frame?.raw[i] ? "codes" : "volts"} per division`}
                value={s.scale[i]}
                min={0}
                max={4}
                unit={frame?.raw[i] ? "codes/div" : "V/div"}
                text={String(
                  frame?.raw[i]
                    ? [8, 16, 32, 64, 128][s.scale[i]]
                    : volts[s.scale[i]],
                )}
                change={(v) => channel("scale", i, v)}
              />
            </div>
            <div className="knob">
              <span className="label">
                <Icon path={icons.position} />
                Position
              </span>
              <Dial
                label={`CH${i + 1} position`}
                value={s.pos[i]}
                min={-30}
                max={30}
                unit="div"
                text={(s.pos[i] / 10).toFixed(1)}
                change={(v) => channel("pos", i, v)}
              />
            </div>
          </div>
        </section>
      ))}
    </aside>
  );
}
