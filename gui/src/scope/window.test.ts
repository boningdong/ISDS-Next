import { test, expect } from "vitest";
import { decode } from "../backend/session";
import { timeWindow } from "./window";

function packet(fields = {}, point: number | null = 0.5) {
  const frame = {
    trigger: { source: 1, level: 0.5, mode: 0, falling: false },
    number: "2",
    raw: [false, false],
    spectra: [false, false],
    estimated: true,
    unknown: true,
    rate: 16e6,
    length: 16384,
    total: 1024,
    captureStart: -437.5,
    span: 2000,
    pan: 0,
    hit: true,
    values: [null, null],
    continuity: "Unknown",
    spectrum: false,
    frequency: 0,
    peak: 0,
    ...fields,
  };
  const header = new TextEncoder().encode(
    JSON.stringify({
      frame,
      v: 1,
      basis: "a",
      owner: true,
      ai: "0",
      rates: [16e6],
      rate: 16e6,
      length: 16384,
      pending: false,
      status: "Running",
      held: false,
      recording: false,
      failure: null,
      saved: [],
      player: null,
    }),
  );
  const stride = point === null ? 4 : 12;
  const data = new ArrayBuffer(4 + header.length + 4 * stride),
    v = new DataView(data);
  v.setUint32(0, header.length, true);
  new Uint8Array(data, 4, header.length).set(header);
  for (let i = 0; point !== null && i < 4; i++) {
    const pos = 4 + header.length + i * stride;
    v.setUint32(pos, 1, true);
    v.setFloat32(pos + 4, point, true);
  }
  return data;
}
test("navigator and capture share one time axis across partial overlap", () => {
  const window = (fields = {}) =>
    timeWindow(decode(packet(fields)).status.frame!);
  expect(window().view).toEqual([0, 1]);
  expect(window().plot).toEqual([562.5 / 2000, 1586.5 / 2000]);
  expect(window({ span: 200 }).missing).toBe(false);
  const p = window({ span: 200, pan: -400 });
  expect(p.duration).toBe(1086.5);
  expect(p.view).toEqual([0, 200 / 1086.5]);
  expect(p.overview).toEqual([62.5 / 1086.5, 1]);
  expect(p.plot).toEqual([62.5 / 200, 1]);
});
test("singleton replay allows the sample and the midpoint after zoom", () => {
  const fields = {
    rate: 1000,
    length: 1,
    total: 1000,
    captureStart: -500,
    hit: false,
  };
  const centered = timeWindow(decode(packet(fields, 0.25)).status.frame!);
  expect([centered.min, centered.max]).toEqual([-500, 0]);
  const zoom = timeWindow(
    decode(packet({ ...fields, span: 200 }, null)).status.frame!,
  );
  expect(zoom.view).toEqual([0.4, 0.6]);
  expect(zoom.missing).toBe(false);
  expect(decode(packet({ ...fields, pan: -500 })).status.frame?.pan).toBe(-500);
  for (const pan of [-501, 1])
    expect(() => decode(packet({ ...fields, pan }))).toThrow();
});
test("invalid clocks, offsets, trace data and lengths fail closed", () => {
  for (const fields of [
    { pan: 600 },
    { captureStart: 1 },
    { span: 1024 },
    { total: 1000 },
    { rate: 0 },
  ])
    expect(() => decode(packet(fields))).toThrow();
  for (const data of [
    packet({}, NaN),
    packet({}, 1.1),
    packet().slice(0, -1),
    new ArrayBuffer(600001),
  ])
    expect(() => decode(data)).toThrow();
});

test("rolling pan uses the newest capture end and validates its bounds", () => {
  const history = { duration: 50000, offset: -10000, receipt: true };
  const fields = { span: 20000, pan: 586.5 - 20000, history };
  const nav = timeWindow(decode(packet(fields, -0)).status.frame!);
  expect(nav.view).toEqual([0.4, 0.8]);
  expect([nav.min, nav.pan, nav.max]).toEqual([-30000, -10000, 0]);
  for (const change of [
    { duration: 10000001 },
    { duration: 1000 },
    { offset: 10 },
    { offset: -30001 },
    { receipt: 1 },
  ])
    expect(() =>
      decode(packet({ ...fields, history: { ...history, ...change } })),
    ).toThrow();
  expect(() => decode(packet({ ...fields, pan: 0 }))).toThrow();
});
