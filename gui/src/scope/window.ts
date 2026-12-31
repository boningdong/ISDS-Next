import { type Frame, scopePanMax } from "../backend/session";

// The packet already places trace points in these two coordinate systems.
export function timeWindow(f: Frame) {
  if (f.history) {
    const { duration: available, offset } = f.history;
    const duration = Math.max(available, f.span);
    const end = 1 + offset / duration;
    const coverage = [1 - available / duration, 1];
    return {
      duration,
      pan: offset,
      min: f.span - duration,
      max: 0,
      view: [end - f.span / duration, end],
      overview: coverage,
      plot: coverage,
      missing: available < f.span,
    };
  }
  const left = f.pan - f.span / 2,
    right = left + f.span;
  const start = f.captureStart,
    end = start + f.total;
  const first = Math.min(left, start),
    duration = Math.max(right, end) - first;
  return {
    duration,
    pan: f.pan,
    min: start,
    max: scopePanMax(end, 1e6 / f.rate, f.length),
    view: [(left - first) / duration, (right - first) / duration],
    overview: [(start - first) / duration, (end - first) / duration],
    plot: [
      Math.max(0, (start - left) / f.span),
      Math.min(1, (end - left) / f.span),
    ],
    missing: !f.spectrum && (left < start - 1e-8 || right > end + 1e-8),
  };
}

export function shadeMissing(
  ctx: CanvasRenderingContext2D,
  axis: string,
  left: number,
  width: number,
  top: number,
  height: number,
  coverage: number[],
  labelY?: (x: number, half: number) => number | undefined,
) {
  const [a, b] = coverage;
  for (const [start, end, boundary] of [
    [0, a, a],
    [b, 1, b],
  ]) {
    const x = left + start * width,
      w = (end - start) * width;
    if (w < 0.01) continue;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, top, w, height);
    ctx.clip();
    ctx.fillStyle = ctx.strokeStyle = axis;
    ctx.globalAlpha = 0.05;
    ctx.fillRect(x, top, w, height);
    ctx.globalAlpha = 0.22;
    ctx.beginPath();
    for (let i = 0; i < w + height; i += 9) {
      ctx.moveTo(x + i, top);
      ctx.lineTo(x + i - height, top + height);
    }
    ctx.stroke();
    ctx.restore();
    ctx.save();
    ctx.strokeStyle = axis;
    ctx.setLineDash([3, 4]);
    ctx.beginPath();
    ctx.moveTo(left + boundary * width, top);
    ctx.lineTo(left + boundary * width, top + height);
    ctx.stroke();
    const label = "No samples";
    const half = ctx.measureText(label).width / 2;
    const y =
      height >= 120 && w >= 2 * half + 20
        ? labelY?.(x + w / 2, half)
        : undefined;
    if (y !== undefined) {
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = axis;
      ctx.fillText(label, x + w / 2, y);
    }
    ctx.restore();
  }
}
