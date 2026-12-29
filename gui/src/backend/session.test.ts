import { expect, test } from "vitest";
import { decode } from "./session";
test("reject oversized, truncated or unversioned native frames", () => {
  for (const data of [
    new ArrayBuffer(2),
    new ArrayBuffer(600001),
    new Uint8Array([2, 0, 0, 0, 123, 125]).buffer,
  ])
    expect(() => decode(data)).toThrow();
});
