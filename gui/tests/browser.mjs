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
const options = {
  viewport: { width: 1440, height: 900 },
  deviceScaleFactor: Number(process.env.DPR || 1),
};
const page = await browser.newPage(options);
const ref = await browser.newPage(options);
for (const p of [ref, page])
  await p.addInitScript(() => {
    const stroke = CanvasRenderingContext2D.prototype.stroke;
    CanvasRenderingContext2D.prototype.stroke = function (...args) {
      const result = stroke.apply(this, args);
      const c = this.canvas;
      if (c.isConnected)
        window.lastPaint = [
          c.width,
          c.height,
          document.body.dataset.look,
          document.body.dataset.theme,
        ];
      return result;
    };
  });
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
      if (cmd === "poll") {
        const data = Uint8Array.from(result.Ok);
        window.latest = JSON.parse(
          new TextDecoder().decode(
            data.slice(4, 4 + new DataView(data.buffer).getUint32(0, true)),
          ),
        );
      }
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
  await p.waitForFunction(
    () => {
      const c = document.querySelector("canvas"),
        [w, h, look, theme] = window.lastPaint ?? [];
      return (
        w === Math.round(c.clientWidth * devicePixelRatio) &&
        h === Math.round(c.clientHeight * devicePixelRatio) &&
        c.width === w &&
        c.height === h &&
        document.body.dataset.look === look &&
        document.body.dataset.theme === theme
      );
    },
    null,
    { timeout: 6000 },
  );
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
  if (process.env.CHECK_COMPACT) {
    const { checkCompact } = await import("./compact.mjs");
    await checkCompact(page, home, output);
    assert.deepEqual(errors, []);
  } else if (process.env.CHECK_FOOTER) {
    const { checkFooter } = await import("./footer.mjs");
    await checkFooter(page, output);
    assert.deepEqual(errors, []);
  } else await standardViews();
} finally {
  writeFileSync(resolve(output, "geometry.json"), JSON.stringify(log, null, 2));
  await page.screenshot({ path: resolve(output, "last.png") });
  await browser.close();
  rust.stdin.end();
}
async function standardViews() {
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
  for (const width of [
    1151, 1150, 1049, 1051, 921, 919, 768, 767, 621, 620, 361, 360, 359, 1440,
  ]) {
    for (const p of [ref, page]) {
      await p.setViewportSize({ width, height: width === 1440 ? 900 : 720 });
      await p.evaluate(
        () =>
          new Promise((done) =>
            requestAnimationFrame(() => requestAnimationFrame(done)),
          ),
      );
    }
    const bounds = async (p) =>
      p.evaluate(() =>
        [".tools", "canvas", "aside"].map((s) => {
          const { width, height, x, y } = document
            .querySelector(s)
            .getBoundingClientRect();
          return [width, height, x, y];
        }),
      );
    assert.deepEqual(
      await bounds(page),
      await bounds(ref),
      `breakpoint ${width}`,
    );
  }
  for (const p of [ref, page]) {
    await p.evaluate(() => document.activeElement.blur());
    for (const key of ["c", "m", "m", "c"]) await p.keyboard.press(key);
    assert.equal(
      await p.locator("#overlay").getAttribute("aria-pressed"),
      "false",
    );
    assert.equal(
      await p.locator("#cursor").getAttribute("aria-pressed"),
      "false",
    );
    const dial = p.getByRole("slider", {
      name: "CH1 volts per division",
      exact: true,
    });
    const b = await dial.boundingBox();
    await p.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await p.mouse.down({ button: "right" });
    await p.mouse.move(b.x + b.width / 2, b.y + b.height / 2 - 20);
    await p.mouse.up({ button: "right" });
    assert.equal(await dial.getAttribute("aria-valuenow"), "2");
    for (const [key, angle, sweep] of [
      ["Home", -135, 0],
      ["End", 135, 100],
      ["ArrowLeft", 67.5, 75],
      ["ArrowLeft", 0, 50],
    ]) {
      await dial.press(key);
      if (p === page) await click("#gear");
      assert.deepEqual(
        await p
          .locator(".knob-sample[data-look=cyber]")
          .evaluate((el) =>
            ["--turn", "--sweep"].map((k) =>
              parseFloat(getComputedStyle(el).getPropertyValue(k)),
            ),
          ),
        [angle, sweep],
      );
      if (p === page) await p.keyboard.press("Escape");
    }
    await dial.press("End");
    assert.equal(await dial.getAttribute("aria-valuenow"), "4");
    await dial.press("ArrowLeft");
    assert.equal(await dial.getAttribute("aria-valuenow"), "3");
    await dial.press("ArrowLeft");
    const box = await p.locator("canvas").boundingBox();
    await p.mouse.move(box.x + box.width / 2, box.y + 18);
    await p.mouse.down();
    await p.mouse.move(box.x + box.width / 2 + 35, box.y + 18);
    await p.mouse.up();
    if (p === page) {
      await p.waitForFunction(() => window.latest.frame.pan > 400);
      const pan = await p.evaluate(() => window.latest.frame.pan);
      await click("#minus");
      await p.waitForFunction(() => window.latest.frame.span === 1000);
      assert.equal(await p.evaluate(() => window.latest.frame.pan), pan);
      await click("#plus");
      await p.waitForFunction(() => window.latest.frame.span === 2000);
    }
    await p.locator("#grid").click();
    assert.equal(
      await p.locator("#grid").getAttribute("aria-pressed"),
      "false",
    );
    await p.locator("#grid").click();
    if (p === page) assert.equal(await p.locator("#float").count(), 0);
    await p.locator("#hide").click();
    assert.equal(await p.locator("#readings").isVisible(), false);
    await p.locator("#hide").click();
    assert(await p.locator("#readings").isVisible());
  }
  await click("#gear");
  await click("#themes button[data-id=silver]");
  await click("#looks button[data-look=cyber]");
  assert.equal(await page.locator("body").getAttribute("data-theme"), "arc");
  await click("#looks button[data-look=lab]");
  assert.equal(await page.locator("body").getAttribute("data-theme"), "silver");
  await page.getByText("Reset design", { exact: true }).click();
  assert.equal(await page.locator("body").getAttribute("data-theme"), "tungsten");
  await page.getByText("Measurements", { exact: true }).first().click();
  await page.selectOption("#columns", "1");
  assert.equal(await page.locator("#columns").inputValue(), "1");
  await page.getByRole("button", { name: "Reset measurements" }).click();
  assert.equal(await page.locator("#columns").inputValue(), "2");
  await page.keyboard.press("Escape");
  await click("#cursor");
  const bounds = await page.locator("canvas").boundingBox();
  await page.mouse.move(bounds.x + bounds.width * 0.35, bounds.y + 160);
  await page.mouse.down();
  await page.mouse.move(bounds.x + bounds.width * 0.45, bounds.y + 160);
  await page.mouse.up();
  assert.match(await page.locator("#delta").textContent(), /Δ 4\d\d.*µs/);
  await page.reload();
  await page.getByText(/Simulated · Paused/).waitFor({ timeout: 6000 });
  await page.selectOption("#rate", "48000000");
  await page.waitForFunction(() => window.latest.rate === 48000000);
  assert.equal(await page.locator("#time").innerText(), "200 µs/div");
  await click("#pause");
  await page.waitForFunction(() => window.latest.frame.rate === 48000000);
  assert.equal(await page.locator("#time").innerText(), "200 µs/div");
  assert.equal(await page.evaluate(() => window.latest.frame.span), 2000);
  assert(
    Math.abs(
      (await page.evaluate(() => window.latest.frame.total)) - 1000 / 3,
    ) < 1e-8,
  );
  await click("#cursor");
  assert.equal(await page.locator("#delta").innerText(), "Δ 600 µs");
  await click("#reset");
  await page.waitForFunction(() => window.latest.frame.rate === 1000000);
  assert.equal(await page.locator("#rate").inputValue(), "1000000");
  await click("#expand");
  await click("#expand");
  const level = page.getByRole("slider", {
    name: "Trigger level",
    exact: true,
  });
  await level.press("End");
  await click("#single");
  await page.waitForFunction(
    () => window.latest.status === "Waiting for trigger",
  );
  const armed = await page.evaluate(() => window.latest.frame.number);
  await page.reload();
  await page.waitForFunction(
    () => window.latest?.status === "Waiting for trigger",
  );
  assert.match(await page.locator("#summary").innerText(), /Single.*10.00 V/);
  assert.equal(await page.evaluate(() => window.latest.frame.number), armed);
  await click("#reset");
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
  await page.reload();
  await page
    .getByText(/Simulated · Single · Recording/)
    .waitFor({ timeout: 6000 });
  assert.match(await page.locator("#summary").innerText(), /Single.*0.50 V/);
  await level.press("End");
  assert.match(
    await page.locator("#summary").innerText(),
    /Held: Single.*0.50 V.*Next:.*10.00 V/,
  );
  const basis = await page.evaluate(() => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    let fail = true;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (fail && cmd === "poll") {
        fail = false;
        throw Error("lost reply");
      }
      return invoke(cmd, args);
    };
    return window.latest.basis;
  });
  await page.getByText(/Restore host · Recording/).waitFor({ timeout: 5000 });
  for (const choice of ["Simulator", "Open .isds file"]) {
    const prompt = page
      .waitForEvent("dialog", { timeout: 3000 })
      .then(async (dialog) => {
        assert.match(dialog.message(), /recording/);
        await dialog.dismiss();
      });
    await page.locator(".empty").getByText(choice, { exact: true }).click();
    await prompt;
  }
  await page.getByText(/Restore host · Recording/).click();
  await page
    .getByText(/Simulated · Single · Recording/)
    .waitFor({ timeout: 5000 });
  assert.equal(await page.evaluate(() => window.latest.basis), basis);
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
  await page.reload();
  await page
    .locator("#status")
    .filter({ hasText: "Recorded" })
    .waitFor({ timeout: 6000 });
  await click("#cursor");
  await page.getByRole("button", { name: "Spectrum", exact: true }).click();
  await page
    .locator("#delta")
    .filter({ hasText: /[1-9].* kHz/ })
    .waitFor({ timeout: 8000 });
  await shot(page, "spectrum");
  await page.getByRole("button", { name: "Live", exact: true }).click();
  await page
    .locator("#status")
    .filter({ hasText: "Simulated · Single" })
    .waitFor({ timeout: 4000 });
  page.once("dialog", (dialog) => dialog.accept());
  await click(".device");
  await page.locator(".empty").waitFor({ timeout: 5000 });
  await page.reload();
  await page.locator("#gear").click();
  assert.equal(
    await page.locator("#looks button[aria-pressed=true]").textContent(),
    "Lab",
  );
  await page.evaluate(() => localStorage.setItem("isds-desktop-v1", "invalid"));
  await page.reload();
  await page.locator("#gear").click();
  assert.equal(
    await page.locator("#looks button[aria-pressed=true]").textContent(),
    "Space Age",
  );
  assert.deepEqual(errors, []);
  console.log("Completed", log.length, "views");
}
