import { useEffect, useRef, useState } from "react";
import { Icon, variables } from "../shared/Controls";
import { readingIcons } from "../shared/icons";
import { metrics, useDesign } from "../settings/preferences";
import { type Geometry, plot } from "./plot";
import { captureDrag } from "./drag";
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
    tap = useRef<{ x: number; y: number; time: number } | null>(null),
    geometry = useRef<Geometry | undefined>(undefined),
    pointer = useRef<number | null>(null),
    drag = useRef<((x: number, y: number) => void) | null>(null);
  function cancel() {
    const canvas = ref.current,
      id = pointer.current;
    pointer.current = null;
    drag.current = null;
    if (id !== null && canvas?.hasPointerCapture(id))
      canvas.releasePointerCapture(id);
  }
  function valid(canvas: HTMLCanvasElement, g?: Geometry) {
    return (
      g &&
      g.width === canvas.clientWidth &&
      g.height === canvas.clientHeight &&
      g.spectrum === useView.getState().spectrum &&
      getComputedStyle(canvas).visibility === "visible"
    );
  }
  useEffect(() => {
    const canvas = ref.current!;
    function invalidate() {
      cancel();
      geometry.current = undefined;
      canvas.classList.remove("overview");
    }
    function paint() {
      if (
        !canvas.isConnected ||
        getComputedStyle(canvas).visibility !== "visible"
      ) {
        invalidate();
        return;
      }
      if (drag.current && !valid(canvas, geometry.current)) invalidate();
      const { profiles, look } = useDesign.getState();
      geometry.current = plot(
        canvas,
        useView.getState(),
        profiles[look],
        current(),
      );
      if (!geometry.current) invalidate();
    }
    window.addEventListener("resize", invalidate);
    const stop = subscribe(canvas, paint);
    const style = useDesign.subscribe(() => requestAnimationFrame(paint));
    return () => {
      invalidate();
      window.removeEventListener("resize", invalidate);
      stop();
      style();
    };
  }, []);
  return (
    <canvas
      ref={ref}
      aria-label="Two-channel oscilloscope"
      tabIndex={0}
      aria-keyshortcuts="Home"
      onKeyDown={(e) => {
        if (e.key === "Home" && !useView.getState().spectrum) {
          e.preventDefault();
          edit({ pan: 0 });
        }
      }}
      onDoubleClick={(e) => {
        const g = geometry.current;
        const { offsetX: x, offsetY: y } = e.nativeEvent;
        if (
          g &&
          !g.spectrum &&
          valid(e.currentTarget, g) &&
          y < g.strip &&
          x >= g.left &&
          x <= g.left + g.W
        )
          edit({ pan: 0 });
      }}
      onPointerDown={(e) => {
        if (e.button !== 0 || !e.isPrimary) return;
        const g = geometry.current;
        if (!g || !valid(e.currentTarget, g)) return;
        const { offsetX: x, offsetY: y } = e.nativeEvent,
          s = useView.getState(),
          meta = current()?.status.frame;
        const p = (x - g.left) / g.W;
        if (p < 0 || p > 1 || y > g.bot) return;
        if (y < g.strip && meta) {
          const nav = g.navigator;
          if (e.pointerType === "touch" && !s.spectrum) {
            const prev = tap.current;
            tap.current = { x, y, time: e.timeStamp };
            if (
              prev &&
              e.timeStamp - prev.time < 350 &&
              Math.hypot(x - prev.x, y - prev.y) < 12
            ) {
              tap.current = null;
              edit({ pan: 0 });
              return;
            }
          }
          drag.current = (next) =>
            edit({
              pan: clamp(
                nav.pan + ((next - x) * nav.duration) / g.W,
                nav.min,
                nav.max,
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
          s.enabled[s.source] &&
          g.ty >= g.top &&
          g.ty <= g.bot &&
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
        if (drag.current) {
          pointer.current = e.pointerId;
          captureDrag(e.currentTarget, e.pointerId);
        }
      }}
      onPointerMove={(e) => {
        const { offsetX, offsetY } = e.nativeEvent;
        if (
          tap.current &&
          Math.hypot(offsetX - tap.current.x, offsetY - tap.current.y) > 12
        )
          tap.current = null;
        e.currentTarget.classList.toggle(
          "overview",
          offsetY < (geometry.current?.strip ?? 0),
        );
        if (!valid(e.currentTarget, geometry.current)) return cancel();
        if (
          pointer.current === e.pointerId &&
          e.currentTarget.hasPointerCapture(e.pointerId)
        )
          drag.current?.(offsetX, offsetY);
      }}
      onLostPointerCapture={cancel}
      onPointerUp={cancel}
      onPointerCancel={cancel}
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
    [hidden, hide] = useState(false),
    [compact, setCompact] = useState(false),
    [open, setOpen] = useState(false);
  const dock = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const article = dock.current!.closest("article")!;
    const observer = new ResizeObserver(() => {
      // A docked table can claim 45vh plus its case gap. Base this decision
      // on the article, so hiding the table cannot resize its own threshold.
      const limit = floating
        ? article.clientWidth < 465
          ? 380
          : 210
        : Math.min(380, 150 + window.innerHeight * 0.45);
      const small =
        article.clientHeight < limit && !article.closest(".settings");
      setCompact(small);
      if (!small) setOpen(false);
    });
    observer.observe(article);
    return () => observer.disconnect();
  }, [preview, expanded, floating]);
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
    <>
      {compact && !expanded && (
        <button
          id="measurements"
          aria-label={open ? "Back to plot" : "Measurement values"}
          aria-expanded={open}
          aria-controls="dock"
          onClick={() => setOpen(!open)}
        >
          {open ? "Back to plot" : "Values"}
        </button>
      )}
      <div
        ref={dock}
        id="dock"
        hidden={(expanded && !preview) || (compact && !open)}
        className={`${compact ? "compact float" : floating || preview ? "float" : ""} ${p.corner % 2 ? "right" : ""} ${p.corner > 1 ? "top" : ""}`}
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
          <button
            hidden={compact}
            className="push"
            id="float"
            onClick={() => float(!floating)}
          >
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
            {!s.enabled.some(Boolean) && (
              <p>Enable a channel to see readings.</p>
            )}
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
                      style={variables({
                        "--mark": i ? "var(--b)" : "var(--a)",
                      })}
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
    </>
  );
}
