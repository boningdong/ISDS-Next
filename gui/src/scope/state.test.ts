import { expect, test } from "vitest";
import { resetRate } from "./state";

test("Reset requests a supported default only for an eligible live operator", () => {
  const state = {
    basis: "12:3:4",
    rate: 48_000_000,
    rates: [1_000_000, 48_000_000],
    pending: false,
    ai: "0",
    player: null,
  };
  expect(resetRate(state)).toEqual({
    op: "rate",
    basis: "12:3:4",
    rate: 1_000_000,
  });
  expect(resetRate(null)).toBeUndefined();
  for (const change of [
    { pending: true },
    { ai: "9" },
    { rate: 1_000_000 },
    { rates: [48_000_000] },
    { player: { name: "clip", index: 1, total: 2 } },
  ]) {
    expect(resetRate({ ...state, ...change })).toBeUndefined();
  }
});
