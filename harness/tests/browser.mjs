// Headless browser evidence has no native window or desktop automation access.
import { createRequire } from "node:module";
import { realpathSync, writeFileSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { once } from "node:events";
import assert from "node:assert/strict";

const { chromium } = createRequire(resolve("package.json"))("playwright");
const dist = realpathSync("dist");
const browser = await chromium.launch({
  channel: "chrome",
  chromiumSandbox: true,
  headless: true,
});
const rust = spawn(
  resolve(process.env.CARGO_TARGET_DIR, "debug/examples/offline"),
  [],
  { cwd: process.env.HOME, stdio: ["pipe", "pipe", "inherit"] },
);
const exited = once(rust, "exit");
const requests = [];
createInterface({ input: rust.stdout }).on("line", (line) =>
  requests.shift()(JSON.parse(line)),
);
try {
  const page = await browser.newPage({
    viewport: { width: 1440, height: 900 },
    serviceWorkers: "block",
  });
  page.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (
      url.origin !== "http://localhost" ||
      !/^\/(?:assets\/[\w.-]+\.(js|css)|[\w-]+\.ttf)?$/.test(url.pathname)
    )
      return route.abort();
    const path = realpathSync(
      resolve(dist, url.pathname === "/" ? "index.html" : "." + url.pathname),
    );
    if (!path.startsWith(dist + "/")) return route.abort();
    return route.fulfill({ path });
  });
  await page.exposeFunction(
    "exchange",
    (cmd, args) =>
      new Promise((done) => {
        requests.push(done);
        rust.stdin.write(JSON.stringify({ cmd, ...args }) + "\n");
      }),
  );
  await page.addInitScript(() => {
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = {
      invoke: async (cmd, args) => {
        if (cmd === "observation") {
          window.observed = args.snapshot;
          return;
        }
        const result = await window.exchange(cmd, args);
        if (result.Err) throw result.Err;
        if (cmd !== "poll") return result.Ok;
        const data = Uint8Array.from(result.Ok);
        const size = new DataView(data.buffer).getUint32(0, true);
        window.packet = JSON.parse(
          new TextDecoder().decode(data.slice(4, 4 + size)),
        );
        return data.buffer;
      },
    };
  });
  async function shot(name) {
    const png = await page.screenshot();
    writeFileSync(resolve(process.argv[2], name + ".raw"), png, { flag: "wx" });
  }
  await page.goto("http://localhost/");
  await page.getByText("Simulator", { exact: true }).click();
  await page.waitForFunction(() => Number(window.packet?.received) > 2);
  await page.locator("#pause").click();
  await page.getByText(/Simulated · Paused/).waitFor();
  assert.equal(
    await page.evaluate(() => window.packet.frame.values[0][1]),
    2500,
  );
  await page.waitForFunction(() => {
    const canvas = document.querySelector("canvas");
    const pixels = canvas
      .getContext("2d")
      .getImageData(0, 0, canvas.width, canvas.height).data;
    let colored = 0;
    for (let i = 0; i < pixels.length; i += 4)
      if (Math.abs(pixels[i] - pixels[i + 2]) > 70 && pixels[i + 3] > 100)
        colored++;
    return colored > 500;
  });
  await shot("scope");
  const observer = readFileSync("src-tauri/src/observe.js", "utf8");
  async function observe(point = null) {
    await page.evaluate(
      observer.replace("/*POINT*/ null", JSON.stringify(point)),
    );
    return page.evaluate(() => window.observed);
  }
  const canvas = (await observe()).nodes.find((n) => n.role === "canvas");
  await page.evaluate(() => {
    window.observed = null;
  });
  await page.evaluate(observer.replace("/*FRAME*/ false", "true"));
  const frame = await page.evaluate(() => window.observed);
  assert.equal(frame.nodes.find((n) => n.role === "canvas").node, canvas.node);
  await page.locator("#cursor").click();
  const [left, top, w, h] = canvas.bounds;
  const delta = (await observe()).delta;
  await page.mouse.move(left + w * 0.35, top + h * 0.4);
  await page.mouse.down();
  await page.mouse.move(left + w * 0.45, top + h * 0.4, { steps: 5 });
  const mid = await observe();
  assert(
    mid.nodes.some((n) => n.role === "canvas" && n.captured) &&
      mid.delta !== delta,
  );
  await page.setViewportSize({ width: 1400, height: 880 });
  await page.waitForFunction(
    () =>
      document
        .querySelector("canvas")
        .hasPointerCapture(window.__isdsObservation.pointer) === false,
  );
  await page.mouse.move(left + w * 0.55, top + h * 0.4, { steps: 5 });
  await page.mouse.up();
  assert.equal((await observe()).delta, mid.delta);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.locator("#cursor").click();
  await page.getByRole("button", { name: "Spectrum", exact: true }).click();
  await page.waitForFunction(() => window.packet.frame.spectrum);
  await page.waitForTimeout(250);
  await shot("spectrum");
  writeFileSync(
    resolve(process.argv[2], "spectrum.json.raw"),
    JSON.stringify(
      (await observe()).nodes.find((n) => n.role === "canvas").bounds,
    ),
  );
  await page.getByRole("button", { name: "Scope", exact: true }).click();
  await page.waitForFunction(() => !window.packet.frame.spectrum);
  const hide = await page.locator("#hide").boundingBox();
  const hit = await observe([
    Math.floor(hide.x + hide.width / 2),
    Math.floor(hide.y + hide.height / 2),
  ]);
  assert(
    canvas.reachable &&
      hit.hit !== canvas.node &&
      hit.nodes.find((n) => n.id === "hide").node === hit.hit,
  );
  const rate = page.locator("#rate");
  await rate.press("4");
  await page.waitForFunction(() => window.packet.rate === 4000000);
  assert.equal(await rate.inputValue(), "4000000");
  await page.locator("#pause").click();
  await page.waitForFunction(() => window.packet?.frame?.rate === 4000000);
  await page
    .getByRole("slider", { name: "Trigger level", exact: true })
    .press("End");
  await page.getByLabel("Trigger mode").press("n");
  await page.waitForFunction(
    () => window.packet.status === "Waiting for trigger",
  );
  await page.locator("#reset").click();
  await page.waitForFunction(() => window.packet?.frame?.rate === 1000000);
  await page.locator("#pause").click();
  await page.getByText(/Simulated · Paused/).waitFor();
  await page.locator("#gear").click();
  await page.getByRole("button", { name: "Measurements", exact: true }).click();
  const icons = page.getByLabel("Label icons");
  const checked = async () =>
    (await observe()).nodes.find((n) => n.name === "Label icons").checked;
  const initial = await checked();
  assert.equal(typeof initial, "boolean");
  await icons.click();
  assert.equal(await checked(), !initial);
  await icons.click();
  await page.getByRole("button", { name: "Appearance", exact: true }).click();
  for (const [style, color] of [
    ["lab", "paper"],
    ["space", "silver"],
    ["cyber", "graphite"],
  ]) {
    await page.locator(`#looks button[data-look=${style}]`).click();
    await page.locator(`#themes button[data-id=${color}]`).click();
  }
  await page.getByRole("button", { name: "Reset design" }).click();
  for (const [style, color] of [
    ["cyber", "arc"],
    ["lab", "paper"],
    ["space", "silver"],
  ]) {
    await page.locator(`#looks button[data-look=${style}]`).click();
    assert.equal((await observe()).palette, color);
  }
  await page.locator("#looks button[data-look=cyber]").click();
  await page.locator("#themes button[data-id=graphite]").click();
  await shot("settings");
  await page.keyboard.press("Escape");
  assert.deepEqual(
    await page.evaluate(() => [
      document.activeElement.id,
      document.body.dataset.theme,
    ]),
    ["gear", "graphite"],
  );
  await page.locator("#library").click();
  await page.locator("#clips button").first().click();
  await page.getByText(/Recorded ·/).waitFor();
  await page.getByRole("button", { name: "Next frame" }).click();
  await page.getByText("2/4", { exact: true }).waitFor();
  await shot("replay");
  for (const [width, height] of [
    [760, 480],
    [390, 844],
  ]) {
    await page.setViewportSize({ width, height });
    await page.locator("#hide").click();
    assert(
      await page.locator("canvas").evaluate((el) => {
        const { x, y, width, height } = el.getBoundingClientRect();
        return document.elementFromPoint(x + width / 2, y + height / 2) === el;
      }),
    );
    await shot(`plot-${width}`);
    await page.locator("#hide").click();
  }
  await replayTicks(page);
  assert.deepEqual(errors, []);
  console.log(
    "browser",
    await browser.version(),
    "simulated hold, settings, keyboard, replay 2/4",
  );
} finally {
  rust.stdin.end();
  await browser.close();
  assert.equal((await exited)[0], 0);
}

// The generated replay has an applied clock. Its negative endpoint labels
// can be wider than the space between the last grid line and the canvas edge.
async function replayTicks(page) {
  await page.evaluate(() => {
    const ctx = CanvasRenderingContext2D.prototype;
    const clear = ctx.clearRect,
      text = ctx.fillText;
    ctx.clearRect = function (...args) {
      if (this.canvas.isConnected)
        window.axis = { frame: window.packet.frame, ticks: [] };
      return clear.apply(this, args);
    };
    ctx.fillText = function (label, x, y, ...args) {
      if (this.canvas.isConnected && y > this.canvas.clientHeight - 32) {
        const m = this.measureText(label);
        window.axis.ticks.push({
          label,
          left: x - m.actualBoundingBoxLeft,
          right: x + m.actualBoundingBoxRight,
        });
      }
      return text.call(this, label, x, y, ...args);
    };
  });
  const canvas = page.locator("canvas");
  for (const look of ["space", "lab", "cyber"]) {
    await page.locator("#gear").click();
    await page.locator(`#looks button[data-look=${look}]`).click();
    await page.keyboard.press("Escape");
    const box = await canvas.boundingBox();
    for (const sign of [-1, 1]) {
      const dx = sign * (look === "lab" ? 122 : 123);
      const pan = (dx * 16000) / (box.width - 62);
      await page.mouse.move(box.x + 180, box.y + 20);
      await page.mouse.down();
      await page.mouse.move(box.x + 180 + dx, box.y + 20, { steps: 4 });
      await page.mouse.up();
      for (const span of [2000, 5000]) {
        if (span === 5000) await page.locator("#plus").click();
        await page.waitForFunction(
          ([pan, span]) =>
            window.axis?.frame.span === span &&
            Math.abs(window.axis.frame.pan - pan) < 1e-6,
          [pan, span],
        );
        const { frame, ticks } = await page.evaluate(() => window.axis);
        assert.equal(frame.unknown, false);
        assert(ticks.length >= 3);
        for (const [i, tick] of ticks.entries()) {
          assert(
            tick.left >= 0 && tick.right <= box.width,
            JSON.stringify(tick),
          );
          if (i) assert(tick.left - ticks[i - 1].right >= 5);
        }
      }
      await canvas.press("Home");
      await page.locator("#minus").click();
      await page.waitForFunction(
        () => window.axis.frame.span === 2000 && window.axis.frame.pan === 0,
      );
    }
  }
}
