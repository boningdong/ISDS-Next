import { useEffect, useRef, useState } from "react";
import { Icon, variables } from "../shared/Controls";
import { readingIcons } from "../shared/icons";
import { metrics, useDesign } from "../settings/preferences";
import { type Geometry, plot } from "./plot";
import {
  channel,
  clamp,
  current,
  edit,
  subscribe,
  unit,
  useSession,
  useView,
  volts,
} from "./state";

export function Canvas() {
  const ref = useRef<HTMLCanvasElement>(null),
    geometry = useRef<Geometry | undefined>(undefined),
    drag = useRef<((x: number, y: number) => void) | null>(null);
  useEffect(() => {
    const canvas = ref.current!;
    function paint() {
      const { profiles, look } = useDesign.getState();
      geometry.current = plot(
        canvas,
        useView.getState(),
        profiles[look],
        current(),
      );
    }
    const stop = subscribe(canvas, paint);
    const style = useDesign.subscribe(() => requestAnimationFrame(paint));
    return () => {
      stop();
      style();
    };
  }, []);
  return (
    <canvas
      ref={ref}
      aria-label="Two-channel oscilloscope"
      onPointerDown={(e) => {
        if (e.button !== 0 || !e.isPrimary) return;
        const g = geometry.current;
        if (!g) return;
        const { offsetX: x, offsetY: y } = e.nativeEvent,
          s = useView.getState(),
          meta = current()?.status.frame;
        const p = (x - g.left) / g.W;
        if (y < g.strip && meta) {
          const origin = meta.pan;
          drag.current = (next) =>
            edit({
              pan: clamp(
                origin + ((next - x) * meta.total) / g.W,
                -meta.total,
                meta.total,
              ),
            });
        } else if (y < g.top) return;
        else if (s.cursor) {
          const i =
            Math.abs(p - s.points[0]) < Math.abs(p - s.points[1]) ? 0 : 1;
          drag.current = (next) =>
            channel("points", i, clamp((next - g.left) / g.W, 0, 1));
        } else if (
          !s.spectrum &&
          !meta?.raw[s.source] &&
          !current()?.status.player &&
          Math.abs(y - g.ty) < 16
        )
          drag.current = (_, next) =>
            edit({
              level: clamp(
                Math.round(
                  ((g.zero - next) * 10 * volts[s.scale[s.source]]) / g.div,
                ),
                -100,
                100,
              ),
            });
        if (drag.current) e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        const { offsetX, offsetY } = e.nativeEvent;
        e.currentTarget.classList.toggle(
          "overview",
          offsetY < (geometry.current?.strip ?? 0),
        );
        if (e.currentTarget.hasPointerCapture(e.pointerId))
          drag.current?.(offsetX, offsetY);
      }}
      onLostPointerCapture={() => (drag.current = null)}
      onPointerCancel={() => (drag.current = null)}
    />
  );
}

export function Readings({
  expanded,
  preview,
}: {
  expanded: boolean;
  preview: boolean;
}) {
  const s = useView(),
    p = useDesign((d) => d.profiles[d.look]),
    frame = useSession((x) => x.status?.frame);
  const [floating, float] = useState(true),
    [hidden, hide] = useState(false);
  const delta = Math.abs(s.points[1] - s.points[0]);
  const value = (i: number, j: number) => {
    const n = frame?.values[i]?.[j];
    if (n == null) return "—";
    if (j === 4) return unit(n * 1e6);
    if (j === 1)
      return n >= 1000 ? (n / 1000).toFixed(2) + " kHz" : n.toFixed(2) + " Hz";
    return n.toFixed(2) + (frame?.raw[i] ? " codes" : " V");
  };
  return (
    <div
      id="dock"
      hidden={expanded && !preview}
      className={`${floating || preview ? "float" : ""} ${p.corner % 2 ? "right" : ""} ${p.corner > 1 ? "top" : ""}`}
      style={variables({
        "--width":
          Math.max(207, 22 + p.textSize * (12.3 * p.columns - 1.6)) + "px",
        "--size": p.textSize + "px",
        "--gap": p.rowGap + "px",
        "--opacity": p.opacity + "%",
        "--inset": p.inset + "px",
        "--blur": p.blur + "px",
      })}
    >
      <div className="title">
        Measurements{" "}
        <span id="delta">
          {s.cursor && frame
            ? "Δ " +
              (s.spectrum
                ? frame.spectra.some(
                    (available, i) => available && s.enabled[i],
                  )
                  ? ((delta * frame.frequency) / 1000).toFixed(2) + " kHz"
                  : "—"
                : unit(delta * frame.span))
            : ""}
        </span>
        <button className="push" id="float" onClick={() => float(!floating)}>
          {floating ? "Dock" : "Float"}
        </button>
        <button id="hide" onClick={() => hide(!hidden)}>
          {hidden ? "Show" : "Hide"}
        </button>
      </div>
      <div id="readings" hidden={hidden && !preview}>
        <div id="groups">
          {s.enabled.map((on, i) => (
            <details
              open
              key={i}
              hidden={!on}
              style={variables({ "--mark": i ? "var(--b)" : "var(--a)" })}
            >
              <summary>CH{i + 1}</summary>
              <dl>
                {metrics.map(
                  (name, j) =>
                    p.visible[j] && (
                      <div key={name}>
                        <dt>
                          {p.labelIcons && <Icon path={readingIcons[name]} />}
                          {name}
                        </dt>
                        <dd>{value(i, j)}</dd>
                      </div>
                    ),
                )}
              </dl>
            </details>
          ))}
          {!s.enabled.some(Boolean) && <p>Enable a channel to see readings.</p>}
        </div>
        <table>
          <thead>
            <tr>
              {[
                "Channel",
                "Frequency",
                "Period",
                "Peak-to-peak",
                "RMS",
                "Mean",
              ].map((h) => (
                <th key={h}>{h}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {s.enabled.map(
              (on, i) =>
                on && (
                  <tr
                    key={i}
                    style={variables({ "--mark": i ? "var(--b)" : "var(--a)" })}
                  >
                    <td>● CH{i + 1}</td>
                    {[1, 4, 0, 2, 3].map((j) => (
                      <td key={j}>{value(i, j)}</td>
                    ))}
                  </tr>
                ),
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
