import { type View, editedTrigger, unit, times, volts } from "./state";
import type { Preferences } from "../settings/preferences";
import type { Packet } from "../backend/session";
import { timeWindow, shadeMissing } from "./window";
export type Geometry = {
  width: number;
  height: number;
  spectrum: boolean;
  left: number;
  W: number;
  top: number;
  strip: number;
  bot: number;
  span: number;
  navigator: ReturnType<typeof timeWindow>;
  ty: number;
  zero: number;
  div: number;
};
const body = document.body;
const css = (name: string) =>
  getComputedStyle(body)
    .getPropertyValue("--" + name)
    .trim();
const glowLayer = document.createElement("canvas"),
  lamp = glowLayer.getContext("2d")!;
export function plot(
  canvas: HTMLCanvasElement,
  s: View,
  p: Preferences,
  packet?: Packet,
) {
  const ctx = canvas.getContext("2d")!;
  const meta = packet?.status.frame,
    plots = packet?.plots ?? [];
  // Diffuse light can be rendered at half CSS resolution. The graticule and
  // unfiltered trace cores are drawn over it at the display's full resolution.
  function halo(path: Path2D, width: number, strength: number) {
    const w = Math.ceil(canvas.clientWidth / 2),
      h = Math.ceil(canvas.clientHeight / 2);
    if (glowLayer.width !== w || glowLayer.height !== h) {
      glowLayer.width = w;
      glowLayer.height = h;
    }
    lamp.clearRect(0, 0, w, h);
    lamp.save();
    // Put the emitter beyond the edge so only its two soft shadows are visible.
    lamp.setTransform(0.5, 0, 0, 0.5, w, 0);
    lamp.shadowOffsetX = -w;
    lamp.shadowColor = String(ctx.strokeStyle);
    lamp.lineJoin = "round";
    lamp.globalAlpha = 0.8;
    lamp.lineWidth = width + 2;
    lamp.shadowBlur = 6;
    lamp.stroke(path);
    lamp.lineWidth = width + 0.5;
    lamp.shadowBlur = 2;
    lamp.stroke(path);
    lamp.restore();
    ctx.globalAlpha = strength;
    ctx.drawImage(glowLayer, 0, 0, w * 2, h * 2);
  }
  function overviewLayout(height: number, cyber: boolean) {
    if (height < 150) {
      const strip = height >= 76 ? 24 : 0;
      return { strip, top: strip || 3, inset: 2, boxHeight: 20, center: 11 };
    }
    const short = height < 320;
    if (cyber) {
      // Leave a separate row for the 18 px trigger marker below the navigator.
      const strip = short ? 28 : 56,
        inset = short ? 4 : 6;
      return {
        strip,
        top: strip + 20,
        inset,
        boxHeight: strip - 2 * inset,
        center: strip / 2,
      };
    }
    const top = short ? 38 : 76;
    return {
      strip: top,
      top,
      inset: 4,
      boxHeight: top - 14,
      center: (top - 10) / 2,
    };
  }
  function horizontalTicks(
    w: number,
    left: number,
    W: number,
    span: number,
    font: string,
  ) {
    ctx.font = font;
    ctx.textAlign = "center";
    const ticks = Array.from({ length: 11 }, (_, j) => {
      const label =
        s.spectrum && !meta?.frequency
          ? ""
          : s.spectrum
            ? +(((meta?.frequency ?? 0) * j) / 10000).toFixed(2) + " kHz"
            : unit(((j - 5) * span) / 10 + (meta?.pan ?? s.pan));
      const metrics = ctx.measureText(label);
      const half = Math.max(
        metrics.width / 2,
        metrics.actualBoundingBoxLeft,
        metrics.actualBoundingBoxRight,
      );
      const rim = canvas.clientHeight < 150 ? 14 : 6;
      const x = Math.max(
        half + rim,
        Math.min(left + (W * j) / 10, w - rim - half),
      );
      return { label, x, half };
    });
    // Panning can turn “1 ms” into “-5.234 ms”. Keep both endpoints inside
    // the rim and thin the labels without shifting the grid or the traces.
    const fits = (step: number) =>
      ticks.every(
        ({ x, half }, i) =>
          i < step ||
          i % step ||
          x - half >= ticks[i - step].x + ticks[i - step].half + 5,
      );
    const step = w >= 650 && fits(1) ? 1 : fits(2) ? 2 : 5;
    if (step === 2 && !s.spectrum && !meta?.pan) {
      const centered = [ticks[0], ticks[2], ticks[5], ticks[8], ticks[10]];
      if (
        centered.every(
          (t, i) =>
            !i || t.x - t.half >= centered[i - 1].x + centered[i - 1].half + 5,
        )
      )
        return centered;
    }
    return ticks.filter((_, i) => i % step === 0);
  }
  function draw() {
    const w = canvas.clientWidth,
      h = canvas.clientHeight,
      d = devicePixelRatio;
    if (
      canvas.width !== Math.round(w * d) ||
      canvas.height !== Math.round(h * d)
    ) {
      canvas.width = Math.round(w * d);
      canvas.height = Math.round(h * d);
    }
    ctx.setTransform(d, 0, 0, d, 0, 0);
    ctx.clearRect(0, 0, w, h);
    const { look, mode } = body.dataset,
      cyber = look === "cyber";
    const { top, strip, inset, boxHeight, center } = overviewLayout(h, cyber);
    const left = w < 550 ? 40 : 58,
      right = w - 22,
      bot = h - (h < 48 ? 3 : h < 150 ? 21 : 33),
      W = right - left,
      H = bot - top;
    if (W <= 0 || H < 24) return;
    const style = canvas.closest("article")!.style;
    if (
      style.getPropertyValue("--plot-top") !== top + "px" ||
      style.getPropertyValue("--plot-bottom") !== h - bot + "px" ||
      style.getPropertyValue("--plot-left") !== left + "px"
    ) {
      style.setProperty("--plot-left", left + "px");
      style.setProperty("--plot-right", w - right + "px");
      style.setProperty("--plot-top", top + "px");
      style.setProperty("--plot-bottom", h - bot + "px");
    }
    const axis = css("axis"),
      colors = [css("a"), css("b")],
      guide = css("guide"),
      span = meta?.span ?? times[s.time] * 10;
    const screen = css("plot") || css("screen"),
      active = css("active"),
      font = `${w < 550 ? 10 : 11}px ${css("mono")}`;
    const light = cyber ? (p.glow / 100) * (mode === "dark" ? 1 : 0.46) : 0;
    const weight = 2;
    const nav = meta && timeWindow(meta);
    const missing = nav?.missing && !s.spectrum;
    function clipCapture(coverage: number[]) {
      ctx.beginPath();
      ctx.rect(left + coverage[0] * W, 0, (coverage[1] - coverage[0]) * W, h);
      ctx.clip();
    }
    const split = !s.overlay && !s.spectrum && s.enabled.every(Boolean);
    const mid = (i: number) => top + H * (split ? 0.25 + i * 0.5 : 0.5);
    const div = H / (split ? 16 : 8),
      zero = (i: number) => mid(i) - (s.pos[i] / 10) * div;
    const tx = left + W * (0.5 - (meta?.pan ?? s.pan) / span),
      ty = zero(s.source) - ((s.level / 10) * div) / volts[s.scale[s.source]];
    function line(
      x: number,
      y: number,
      a: number,
      b: number,
      c: string,
      l = 1,
    ) {
      ctx.beginPath();
      ctx.moveTo(x, y);
      ctx.lineTo(a, b);
      ctx.strokeStyle = c;
      ctx.lineWidth = l;
      ctx.stroke();
    }
    function text(
      str: string,
      x: number,
      y: number,
      c = axis,
      align: CanvasTextAlign = "center",
    ) {
      ctx.fillStyle = c;
      ctx.font = font;
      ctx.textAlign = align;
      ctx.textBaseline = "middle";
      if (cyber && align === "right") ctx.fillText(str, x, y, x - 4);
      else ctx.fillText(str, x, y);
    }
    function tagWidth(str: string) {
      return str.length * 7 + 9;
    }
    function tag(str: string, x: number, y: number, c: string) {
      const size = tagWidth(str);
      ctx.fillStyle = c;
      ctx.beginPath();
      if (ctx.roundRect)
        ctx.roundRect(
          x - size / 2,
          y - 9,
          size,
          18,
          look === "space" ? 9 : look === "cyber" ? 5 : 3,
        );
      else ctx.rect(x - size / 2, y - 9, size, 18);
      if (look === "cyber") {
        // Mask the grid and the guide under the text before tinting the marker.
        ctx.fillStyle = screen;
        ctx.fill();
        ctx.fillStyle = c + "1a";
        ctx.fill();
        text(str, x, y, c);
        return;
      }
      ctx.fill();

      text(str, x, y, screen);
    }
    function tracePath(i: number, mini: boolean) {
      const points = plots[i * 2 + (mini ? 0 : 1)];
      const path = new Path2D();
      if (!s.enabled[i] || !points || (!mini && meta?.spectrum !== s.spectrum))
        return path;
      for (let k = 0; k < points.length; k += 2) {
        const x = Math.abs(points[k]) * W;
        let y = points[k + 1];
        if (meta?.raw[i] && (mini || !s.spectrum))
          y = (y - 128) / (mini ? 32 : [8, 16, 32, 64, 128][s.scale[i]]);
        if (mini)
          y = cyber
            ? inset + boxHeight * (0.28 + i * 0.48 - y * 0.067)
            : (top - 16) * (0.35 + i * 0.36) - y * (top - 16) * 0.06;
        else if (s.spectrum) y = bot - (H * y) / (meta?.peak || 1);
        else y = zero(i) - (y * div) / (meta?.raw[i] ? 1 : volts[s.scale[i]]);
        if (points[k] < 0 || Object.is(points[k], -0)) {
          path.moveTo(left + x, y);
          // A singleton or subpixel capture still represents a real sample.
          if (meta?.history) path.lineTo(left + x, y);
        } else path.lineTo(left + x, y);
      }
      return path;
    }
    function trace(path: Path2D, i: number, glowing = false) {
      if (!path) return;
      ctx.save();
      ctx.beginPath();
      ctx.rect(left, mid(i) - (split ? H / 4 : H / 2), W, split ? H / 2 : H);
      ctx.clip();
      // Rolling points are already clipped by time in Rust. Keep the stroke
      // visible when a whole capture occupies less than one screen pixel.
      if (missing && !meta?.history) clipCapture(nav.plot);
      ctx.strokeStyle = colors[i];
      if (meta?.history) ctx.lineCap = "round";
      ctx.lineJoin = "round";
      if (glowing) halo(path, weight, light * (s.spectrum ? 0.65 : 1));
      else {
        ctx.lineWidth = weight;
        ctx.stroke(path);
      }
      ctx.restore();
    }
    if (strip) {
      if (cyber) {
        const ink = css("ink");
        ctx.fillStyle = ink + "09";
        ctx.fillRect(0, 0, w, strip - 1);
        ctx.fillStyle = ink + "1a";
        ctx.fillRect(0, strip - 1, w, 1);
      }
      if (h >= 320 || (left >= 58 && h >= 150)) {
        const duration = meta ? unit(meta.history?.duration ?? meta.total) : "—";
        ctx.font = font;
        if (missing && h >= 320) {
          const rows = [...duration.split(" "), unit(span), "view"];
          const spacing = Math.min(13, (strip - 4) / 4);
          for (const [i, row] of rows.entries()) {
            ctx.fillStyle = i < 2 ? axis : active;
            ctx.textAlign = "center";
            ctx.textBaseline = "middle";
            ctx.fillText(row, left / 2, center + (i - 1.5) * spacing, left - 5);
          }
        } else if (ctx.measureText(duration).width > left - 8) {
          const [value, suffix] = duration.split(" ");
          text(value, left / 2, center - 7);
          text(suffix, left / 2, center + 7);
        } else text(duration, left / 2, center);
      }
      if (missing)
        shadeMissing(ctx, axis, left, W, inset, boxHeight, nav.overview);
      ctx.save();
      if (missing && !meta?.history) clipCapture(nav.overview);
      if (meta?.history) ctx.lineCap = "round";
      ctx.lineJoin = "round";
      ctx.lineWidth = 1;
      ctx.globalAlpha = 0.62;
      for (let i = 0; i < 2; i++)
        if (s.enabled[i]) {
          ctx.strokeStyle = colors[i];
          ctx.stroke(tracePath(i, true));
        }
      ctx.restore();
      const start = left + W * (nav?.view[0] ?? 0),
        end = left + W * (nav?.view[1] ?? 1);
      const frame = look === "lab" ? axis : active;
      ctx.save();
      ctx.beginPath();
      if ((look === "space" || cyber) && ctx.roundRect)
        ctx.roundRect(
          start,
          inset,
          end - start,
          boxHeight,
          look === "space" ? 15 : 8,
        );
      else ctx.rect(start, inset, end - start, boxHeight);
      ctx.fillStyle = frame + (look === "cyber" ? "18" : "21");
      ctx.fill();
      ctx.strokeStyle = look === "cyber" ? frame + "99" : frame;
      ctx.stroke();
      if (look === "space" || look === "cyber") ctx.lineCap = "round";
      for (const x of [start, end]) {
        if (look === "cyber") {
          line(x, strip * 0.37, x, strip * 0.63, frame, 3);
        } else if (look === "space") {
          line(x, top * 0.34, x, top * 0.54, frame, 6);
          line(x - 1, top * 0.34, x - 1, top * 0.54, "#ffffff55", 1.5);
        } else line(x, top * 0.25, x, top * 0.65, axis, 4);
      }
      ctx.restore();
    }
    if (missing) {
      ctx.font = font;
      const dock = canvas
        .closest("article")
        ?.querySelector("#dock.float")
        ?.getBoundingClientRect();
      const bounds = canvas.getBoundingClientRect();
      shadeMissing(ctx, axis, left, W, top, H, nav.plot, (x, half) => {
        for (let y = top + 46; y < bot - 14; y += 24) {
          if (Math.abs(y - ty) < 18) continue;
          if (
            dock &&
            x + half + bounds.left > dock.left &&
            x - half + bounds.left < dock.right &&
            y + 12 + bounds.top > dock.top &&
            y - 12 + bounds.top < dock.bottom
          )
            continue;
          return y;
        }
      });
    }
    const paths = [tracePath(0, false), tracePath(1, false)];
    if (light) paths.forEach((path, i) => trace(path, i, true));
    if (s.grid) {
      const alpha = 0.18;
      ctx.globalAlpha = alpha;
      for (let x = 0; x <= 10; x++)
        line(left + (x * W) / 10, top, left + (x * W) / 10, bot, axis);
      for (let y = top; y <= bot + 0.1; y += div) line(left, y, right, y, axis);
      ctx.globalAlpha = alpha * 0.38;
      {
        for (let i = 1; i < 50; i++)
          if (i % 5)
            line(
              left + (i * W) / 50,
              top,
              left + (i * W) / 50,
              bot,
              axis,
              0.75,
            );
        for (let i = 1; i < (split ? 32 : 16); i += 2)
          line(
            left,
            top + (i * div) / 2,
            right,
            top + (i * div) / 2,
            axis,
            0.75,
          );
      }
      ctx.globalAlpha = Math.min(1, alpha * 3.8);
      if (look === "space") {
        // A traditional scope graticule carries its short subdivisions along the center axes.
        const center = left + W / 2;
        for (let i = 1; i < (split ? 80 : 40); i++) {
          const y = top + (i * div) / 5,
            tick = i % 5 === 0 ? 4 : 2;
          line(center - tick, y, center + tick, y, axis);
        }
        for (let i = 1; i < 50; i++) {
          const x = left + (i * W) / 50,
            tick = i % 5 === 0 ? 4 : 2;
          for (let j = 0; j < (split ? 2 : 1); j++)
            line(x, mid(j) - tick, x, mid(j) + tick, axis);
        }
      }
      ctx.globalAlpha = 1;
    }
    if (h >= 48)
      for (const { label, x } of horizontalTicks(w, left, W, span, font))
        text(label, x, bot + (h < 150 ? 10 : 17));
    if (!s.spectrum) {
      for (let i = 0; i < 2; i++)
        if (s.enabled[i]) {
          line(left, zero(i), right, zero(i), colors[i] + "55");
          if (H >= 90 && (split || i === s.enabled.indexOf(true)))
            for (let j = -3; j <= 3; j++) {
              const y = mid(i) - j * div;
              if (Math.abs(y - zero(i)) > 14 && (div > 16 || j % 2 === 0))
                text(
                  meta?.raw[i]
                    ? String(
                        Math.round(
                          128 +
                            (j - s.pos[i] / 10) *
                              [8, 16, 32, 64, 128][s.scale[i]],
                        ),
                      )
                    : +((j - s.pos[i] / 10) * volts[s.scale[i]]).toFixed(2) +
                        " V",
                  left - 6,
                  y,
                  axis,
                  "right",
                );
            }
          tag(
            "CH" + (i + 1),
            left / 2,
            zero(i) + (s.overlay ? (i ? 10 : -10) : 0),
            colors[i],
          );
        }
      ctx.setLineDash([4, 4]);
      if (meta?.hit && tx >= left && tx < right) {
        line(tx, top, tx, bot, guide + "a0");
        if (h >= 150) tag("T", tx, top - 9, guide);
      }
      if (!meta?.raw[s.source] && ty >= top && ty <= bot)
        line(left, ty, right, ty, guide + "bb");
      ctx.setLineDash([]);
    }
    paths.forEach((path, i) => trace(path, i));
    if (!meta?.raw[s.source] && !s.spectrum && ty >= top && ty <= bot) {
      const next = editedTrigger(packet?.status, s);
      const label = (next ? "Next " : "") + (s.level / 10).toFixed(2) + " V";
      let x = Math.min(right - 13, w - label.length * 3.5 - (h < 76 ? 65 : 6));
      const values = document.getElementById("measurements");
      if (values) {
        const button = values.getBoundingClientRect();
        const plot = canvas.getBoundingClientRect();
        // Keep the tag centered on the exact trigger voltage.
        if (plot.top + ty - 9 <= button.bottom)
          x = Math.min(x, button.left - plot.left - 4 - tagWidth(label) / 2);
      }
      tag(label, x, ty, guide);
    }
    if (s.cursor)
      s.points.forEach((p, i) => {
        const x = left + W * p;
        line(x, top, x, bot, axis);
        tag(i ? "B" : "A", x, top + 12, axis);
      });
    if (
      !meta ||
      !nav ||
      meta.spectrum !== s.spectrum ||
      !s.enabled.some((on, i) => on && (!s.spectrum || meta.spectra[i]))
    )
      return;
    return {
      width: w,
      height: h,
      spectrum: s.spectrum,
      left,
      W,
      top,
      strip,
      bot,
      span,
      navigator: nav,
      ty,
      zero: zero(s.source),
      div,
    };
  }
  return draw();
}
