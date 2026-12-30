import type { CSSProperties } from "react";
export const variables = (values: Record<string, string | number>) =>
  values as CSSProperties;
export const position = (fraction: number) =>
  variables({
    "--turn": fraction * 270 - 135 + "deg",
    "--sweep": fraction * 100,
  });
export function Face({ stepped = false }) {
  const count = stepped ? 16 : 24;
  const arc = "M21.716 78.284A40 40 0 1 1 78.284 78.284";
  return (
    <>
      <svg
        className="graduations"
        aria-hidden="true"
        viewBox="0 0 100 100"
        fill="none"
      >
        <g className="ticks">
          {Array.from({ length: count + 1 }, (_, i) => (
            <path
              key={i}
              className={i % 4 ? "minor" : "major"}
              transform={`rotate(${(270 * i) / count - 135} 50 50)`}
              d={`M50 8V${i % 4 ? 4 : 0}`}
            />
          ))}
        </g>
        <path className="track" d={arc} />
        <path className="sweep" pathLength="100" d={arc} />
        <circle className="marker" cx="50" cy="10" r="6.2" />
      </svg>
      <span className="knob-cap" aria-hidden="true" />
    </>
  );
}
export function Icon({ path }: { path: string }) {
  return (
    <svg
      className="glyph"
      aria-hidden="true"
      viewBox="0 0 20 20"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinejoin="round"
      strokeLinecap="round"
      fill="none"
    >
      <path d={path} />
    </svg>
  );
}
