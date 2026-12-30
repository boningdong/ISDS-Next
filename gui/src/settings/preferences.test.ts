import { expect, test } from "vitest";
import { restore } from "./preferences";
test("invalid style and individual settings recover without losing other profiles", () => {
  const { look, profiles } = restore({
    look: "steam",
    profiles: {
      lab: { opacity: 70 },
      cyber: {
        glow: -1,
        style: 3,
        visible: [false, false, false, false, false],
      },
    },
  });
  expect(look).toBe("space");
  expect(profiles.lab.opacity).toBe(70);
  expect(profiles.cyber).toMatchObject({
    palette: "arc",
    glow: 25,
    style: 3,
    visible: [true, true, true, true, false],
    opacity: 80,
  });
  expect(profiles.space.palette).toBe("orbit");
});
