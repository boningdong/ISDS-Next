// Run with the offline example, a private fixture home and an empty evidence directory.
import { chromium } from "playwright";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
const [home, output, reference] = process.argv.slice(2);
assert(existsSync(resolve(home, "isds-offline.fixture")));
assert.equal(
  createHash("sha256").update(readFileSync(reference)).digest("hex"),
  "eb5628dc2cb14c62d6e5f9c96aa3ee7f81e045ced2d16c1d6bf0e3cd15fdb943",
);
const browser = await chromium.launch({ channel: "chrome" });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const ref = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const errors = [];
page.on("pageerror", (e) => {
  errors.push(e.message);
  console.error(e);
});
const rust = spawn(
  resolve(process.env.CARGO_TARGET_DIR, "debug/examples/offline"),
  [],
  {
    env: { ...process.env, HOME: home },
    cwd: home,
    stdio: ["pipe", "pipe", "inherit"],
  },
);
const queue = [];
createInterface({ input: rust.stdout }).on("line", (line) =>
  queue.shift()(JSON.parse(line)),
);
await page.exposeFunction(
  "rust",
  (cmd, args) =>
    new Promise((done) => {
      queue.push(done);
      rust.stdin.write(JSON.stringify({ cmd, ...args }) + "\n");
    }),
);
await page.addInitScript(() => {
  window.isTauri = true;
  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd, args) => {
      const result = await window.rust(cmd, args);
      if (result.Err) throw result.Err;
      return cmd === "poll" ? Uint8Array.from(result.Ok).buffer : result.Ok;
    },
  };
});
await page.route("http://localhost/**", (route) => {
  const url = new URL(route.request().url());
  const path = resolve(
    "dist",
    "." + (url.pathname === "/" ? "/index.html" : url.pathname),
  );
  if (!path.startsWith(resolve("dist") + "/") || !existsSync(path))
    return route.abort();
  return route.fulfill({ path });
});
const log = [];
const click = (selector) => page.locator(selector).click({ timeout: 4000 });
const shot = async (p, name) => {
  await p.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) =>
      requestAnimationFrame(() => requestAnimationFrame(done)),
    );
  });
  await p.screenshot({ path: resolve(output, name + ".png") });
  const metrics = await p.evaluate(() =>
    Object.fromEntries(
      [
        "header",
        "nav",
        ".tools",
        "main",
        "aside",
        "canvas",
        "#dock",
        "footer",
        "#lab",
      ].map((sel) => {
        const el = document.querySelector(sel);
        if (!el) return [sel, null];
        const { x, y, width, height } = el.getBoundingClientRect(),
          css = getComputedStyle(el);
        return [
          sel,
          [x, y, width, height, css.backgroundColor, css.color, css.font],
        ];
      }),
    ),
  );
  log.push([name, metrics]);
};
try {
  await page.goto("http://localhost/");
  await page.getByText("Simulator", { exact: true }).click({ timeout: 5000 });
  await page
    .getByText("3.30 V", { exact: true })
    .first()
    .waitFor({ timeout: 8000 });
  await click("#pause");
  await page.getByText(/Simulated · Paused/).waitFor({ timeout: 5000 });
  await ref.goto(pathToFileURL(reference).href);
  await ref.locator("#pause").click();
  for (const look of ["space", "cyber", "lab"]) {
    for (const theme of [
      "orbit",
      "paper",
      "silver",
      "arc",
      "tungsten",
      "graphite",
    ]) {
      await click("#gear");
      await click(`#looks button[data-look=${look}]`);
      await click(`#themes button[data-id=${theme}]`);
      await page.keyboard.press("Escape");
      assert.equal(
        await page.evaluate(() => document.activeElement.id),
        "gear",
      );
      await ref.evaluate(
        ({ look, theme }) => {
          document.querySelector(`#looks button[data-look=${look}]`).click();
          document.querySelector(`#themes button[data-id=${theme}]`).click();
          document.querySelector("[data-finish=glass]").click();
          for (const [k, v] of Object.entries({
            glow: 25,
            panelGlow: 35,
            blur: 4,
            opacity: look === "cyber" ? 80 : 85,
          })) {
            const el = document.getElementById(k);
            el.value = v;
            el.dispatchEvent(new Event("input"));
          }
          document.getElementById("lab").style.display = "none";
        },
        { look, theme },
      );
      const pair = async (label) =>
        Promise.all([
          shot(ref, label + "-reference"),
          shot(page, label + "-actual"),
        ]);
      await pair(look + "-" + theme);
      if (theme === { space: "orbit", cyber: "arc", lab: "tungsten" }[look]) {
        await click("#gear");
        await shot(page, look + "-appearance");
        await page
          .getByRole("button", { name: "Measurements", exact: true })
          .click();
        await shot(page, look + "-measurements");
        await page
          .getByRole("button", { name: "Appearance", exact: true })
          .click();
        await page.keyboard.press("Escape");
        for (const [width, height] of [
          [1024, 768],
          [920, 700],
          [760, 480],
          [390, 844],
          [1440, 900],
        ]) {
          for (const p of [ref, page])
            await p.setViewportSize({ width, height });
          await pair(look + "-" + width);
        }
      }
    }
  }
  await click("#cursor");
  const bounds = await page.locator("canvas").boundingBox();
  await page.mouse.move(bounds.x + bounds.width * 0.35, bounds.y + 160);
  await page.mouse.down();
  await page.mouse.move(bounds.x + bounds.width * 0.45, bounds.y + 160);
  await page.mouse.up();
  assert.match(await page.locator("#delta").textContent(), /Δ/);
  await click("#expand");
  await click("#expand");
  await click("#single");
  await page
    .locator("#status")
    .filter({ hasText: "Single" })
    .waitFor({ timeout: 4000 });
  await click("#record");
  await click("#gear");
  await page
    .locator("#status")
    .filter({ hasText: "Recording" })
    .waitFor({ timeout: 4000 });
  await page.keyboard.press("Escape");
  await click("#record");
  await click("#library");
  await page
    .locator("#clips button")
    .filter({ hasText: "View" })
    .first()
    .click({ timeout: 5000 });
  await page
    .locator("#status")
    .filter({ hasText: "Recorded" })
    .waitFor({ timeout: 4000 });
  await page
    .getByText("3.30 V", { exact: true })
    .first()
    .waitFor({ timeout: 8000 });
  await shot(page, "replay");
  await page.getByRole("button", { name: "Spectrum", exact: true }).click();
  await page
    .locator("#delta")
    .filter({ hasText: /[1-9].* kHz/ })
    .waitFor({ timeout: 8000 });
  await shot(page, "spectrum");
  await page.getByRole("button", { name: "Live", exact: true }).click();
  assert.deepEqual(errors, []);
  console.log("Completed", log.length, "views");
} finally {
  writeFileSync(resolve(output, "geometry.json"), JSON.stringify(log, null, 2));
  await page.screenshot({ path: resolve(output, "last.png") });
  await browser.close();
  rust.stdin.end();
}
