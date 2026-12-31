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
  expect(profiles.lab).not.toHaveProperty("opacity");
  expect(profiles.cyber).toMatchObject({
    palette: "arc",
    glow: 25,
    visible: [true, true, true, true, false],
  });
  expect(profiles.space.palette).toBe("orbit");
});

test("retired overrides disappear while each style keeps its choices", () => {
  const retired = {
    style: 3,
    spacing: 1,
    type: 1,
    weight: 4,
    pattern: 2,
    intensity: 40,
    inset: 12,
    textSize: 10,
    rowGap: 1,
    opacity: 55,
    blur: 21,
  };
  const looks = ["space", "cyber", "lab"] as const;
  const profiles = Object.fromEntries(
    looks.map((look, i) => [
      look,
      {
        ...retired,
        corner: i,
        columns: i + 1,
        labelIcons: false,
        visible: [false, true, false, false, true],
        glow: i,
        color0: "#ff3300",
        palette: "silver",
      },
    ]),
  );
  const loaded = restore({ profiles });
  for (const look of looks) {
    const profile = loaded.profiles[look];
    for (const key in retired) expect(profile).not.toHaveProperty(key);
    expect({ ...profile, ...retired }).toMatchObject(profiles[look]);
  }
  expect(restore(JSON.parse(JSON.stringify(loaded)))).toEqual(loaded);
});
