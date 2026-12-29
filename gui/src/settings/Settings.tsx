import { Face, variables, position } from "../shared/Controls";
import { themes } from "./colors";
import {
  appearance,
  edit,
  matched,
  measurements,
  metrics,
  palette,
  styles,
  useDesign,
  type Look,
  type Palette,
  type Preferences,
} from "./preferences";

type Numeric = {
  [K in keyof Preferences]: Preferences[K] extends number ? K : never;
}[keyof Preferences];
export function Settings({
  measure,
  onTab,
  scale,
  fraction,
}: {
  measure: boolean;
  onTab: (value: boolean) => void;
  scale: number;
  fraction: number;
}) {
  const { look, profiles, unsaved } = useDesign();
  const p = profiles[look],
    cyber = look === "cyber",
    pair = matched[look],
    suggested = themes[pair];
  const same =
    pair === p.palette && p.color0 === suggested.a && p.color1 === suggested.b;
  function range(
    id: Numeric,
    label: string,
    min: number,
    max: number,
    unit = "px",
    step = 1,
  ) {
    const text = p[id] + (unit === "%" ? "" : " ") + unit;
    return (
      <div className="range">
        <label htmlFor={id}>{label}</label>
        <input
          id={id}
          type="range"
          min={min}
          max={max}
          step={step}
          aria-valuetext={text}
          value={p[id]}
          onChange={(e) => edit({ [id]: +e.target.value })}
        />
        <output htmlFor={id}>{text}</output>
      </div>
    );
  }
  function select(id: Numeric, label: string, choices: string[], offset = 0) {
    return (
      <label className="row">
        {label}
        <select
          id={id}
          value={p[id]}
          onChange={(e) => edit({ [id]: +e.target.value })}
        >
          {choices.map((v, i) => (
            <option key={v} value={i + offset}>
              {v}
            </option>
          ))}
        </select>
      </label>
    );
  }
  return (
    <div id="lab" role="region" aria-label="Settings">
      <div id="options">
        <div className="group">
          {["Appearance", "Measurements"].map((tab, i) => (
            <button
              key={tab}
              aria-pressed={measure === !!i}
              onClick={() => onTab(!!i)}
            >
              {tab}
            </button>
          ))}
        </div>
        {unsaved && <span role="alert">Preferences could not be saved.</span>}
        {measure ? (
          <div id="measureOptions">
            {select("corner", "Placement", [
              "Bottom left",
              "Bottom right",
              "Top left",
              "Top right",
            ])}
            {select("columns", "Columns", ["1", "2", "3"], 1)}
            {range("inset", "Edge spacing", 0, 48)}
            {range("textSize", "Text size", 10, 15)}
            {range("rowGap", "Row gap", 1, 12)}
            {range("opacity", "Opacity", 25, 100, "%")}
            {range("blur", "Background blur", 0, 24)}
            <label className="row">
              Label icons
              <input
                type="checkbox"
                checked={p.labelIcons}
                onChange={() => edit({ labelIcons: !p.labelIcons })}
              />
            </label>
            <h3>Floating readings</h3>
            <div id="metrics">
              {metrics.map((name, i) => (
                <label key={name}>
                  <input
                    type="checkbox"
                    checked={p.visible[i]}
                    disabled={
                      p.visible[i] && p.visible.filter(Boolean).length === 1
                    }
                    onChange={() =>
                      edit({
                        visible: p.visible.map((v, j) => (j === i ? !v : v)),
                      })
                    }
                  />
                  {name}
                </label>
              ))}
            </div>
            <button className="box" onClick={() => edit(measurements(look))}>
              Reset measurements
            </button>
          </div>
        ) : (
          <>
            <div id="appearance">
              <div id="looks" role="group" aria-label="Instrument style">
                <h3>Instrument style</h3>
                {(Object.keys(styles) as Look[]).map((id) => (
                  <button
                    key={id}
                    data-look={id}
                    aria-pressed={id === look}
                    onClick={() => edit(id)}
                  >
                    <span
                      aria-hidden="true"
                      data-look={id}
                      data-value={scale}
                      style={id === "cyber" ? position(fraction) : undefined}
                      className="knob-sample"
                    >
                      <Face />
                    </span>
                    {styles[id]}
                  </button>
                ))}
              </div>
              <div id="palette">
                <div className="row">
                  <h3>Color palette</h3>
                  <button
                    id="match"
                    style={variables({
                      "--first": suggested.a,
                      "--second": suggested.b,
                      "--glass": suggested.screen,
                    })}
                    disabled={same}
                    onClick={() => edit(palette(pair))}
                  >
                    {same
                      ? suggested.name + " matched"
                      : "Use " + suggested.name}
                  </button>
                </div>
                <div id="themes">
                  {(Object.keys(themes) as Palette[]).map((id) => {
                    const t = themes[id];
                    return (
                      <button
                        key={id}
                        data-id={id}
                        aria-pressed={p.palette === id}
                        onClick={() => edit(palette(id))}
                      >
                        <svg
                          aria-hidden="true"
                          viewBox="0 0 90 38"
                          preserveAspectRatio="none"
                        >
                          <rect width="90" height="38" fill={t.base} />
                          <rect width="69" height="38" fill={t.screen} />
                          <g strokeWidth="1.8" fill="none">
                            <path
                              d="M0 11q8-15 17 0t17 0 17 0 18 0"
                              stroke={t.a}
                            />
                            <path
                              d="M0 32h9V22h17v10h17V22h17v10h9"
                              stroke={t.b}
                            />
                          </g>
                          <circle cx="79" cy="11" r="4" fill={t.active} />
                          <circle cx="79" cy="27" r="4" fill={t.b} />
                        </svg>
                        {t.name}
                      </button>
                    );
                  })}
                </div>
              </div>
              {cyber && (
                <div className="row" id="finish">
                  Panel finish
                  <div className="group">
                    {["Flat", "Glass"].map((v, i) => (
                      <button
                        key={v}
                        data-finish={v.toLowerCase()}
                        aria-pressed={p.glass === !!i}
                        onClick={() => edit({ glass: !!i })}
                      >
                        {v}
                      </button>
                    ))}
                  </div>
                </div>
              )}
              <div className="row">
                Trace colors
                {(["color0", "color1"] as const).map((key, i) => (
                  <label key={key}>
                    CH{i + 1}{" "}
                    <input
                      type="color"
                      value={p[key]}
                      onChange={(e) => edit({ [key]: e.target.value })}
                    />
                  </label>
                ))}
              </div>
              {range("weight", "Trace width", 0.8, 4, "px", 0.1)}
              {cyber && range("glow", "Waveform glow", 0, 100, "%")}
              {cyber &&
                p.glass &&
                range("panelGlow", "Panel glow", 0, 100, "%")}
              {range("intensity", "Grid intensity", 0, 60, "%")}
              {select("pattern", "Grid pattern", [
                "Lines",
                "Dots",
                "Major only",
              ])}
              {select("style", "Controls", [
                "Inline values",
                cyber ? "Paired gauges" : "Paired knobs",
                "Sliders",
                "Steppers",
              ])}
              {select("spacing", "Spacing", ["Comfortable", "Compact"])}
              {select("type", "Readouts", ["IBM Plex Mono", "Figtree"])}
            </div>
            <button className="box" onClick={() => edit(appearance(look))}>
              Reset design
            </button>
          </>
        )}
      </div>
    </div>
  );
}
