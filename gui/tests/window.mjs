// Run the ignored Rust window_bridge test with a fresh marked HOME.
import { chromium } from "playwright";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { existsSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { once } from "node:events";
import assert from "node:assert/strict";

const [binary, dist, out, mode] = process.argv.slice(2);
assert([undefined, "base", "cost"].includes(mode));
assert(existsSync(resolve(process.env.HOME, "isds-offline.fixture")));
mkdirSync(out, { mode: 0o700 });
const browser = await chromium.launch({
  channel: "chrome",
  chromiumSandbox: true,
});
const child = spawn(binary, ["window_bridge", "--ignored", "--nocapture"], {
  stdio: ["pipe", "pipe", "inherit"],
  cwd: process.env.HOME,
});
const exit = once(child, "exit"),
  queue = [];
child.on("exit", () =>
  queue.splice(0).forEach(({ reject }) => reject(Error("bridge exited"))),
);
createInterface({ input: child.stdout }).on("line", (line) => {
  if (line.startsWith("reply ")) queue.shift().done(JSON.parse(line.slice(6)));
  else console.log(line);
});
function request(cmd, args = {}) {
  return new Promise((done, reject) => {
    if (child.exitCode !== null) return reject(Error("bridge unavailable"));
    queue.push({ done, reject });
    child.stdin.write(JSON.stringify({ cmd, ...args }) + "\n");
  });
}
console.log(browser.version());
const errors = [];
try {
  for (const width of mode ? [1280] : [1280, 390])
    for (const look of mode ? ["cyber"] : ["space", "lab", "cyber"])
      await run(width, look);
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
  child.stdin.end();
  assert.equal((await exit)[0], 0);
}

async function run(width, look) {
  const page = await browser.newPage({
    viewport: { width, height: width === 390 ? 844 : 800 },
    serviceWorkers: "block",
  });
  page.setDefaultTimeout(6000);
  page.on("pageerror", (e) => {
    console.error(e);
    errors.push(e.message);
  });
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url()),
      path = resolve(
        dist,
        "." + (url.pathname === "/" ? "/index.html" : url.pathname),
      );
    if (
      url.origin !== "http://localhost" ||
      !path.startsWith(resolve(dist) + "/") ||
      !existsSync(path)
    )
      return route.abort();
    return route.fulfill({ path });
  });
  let polling = false,
    delay = false;
  await page.exposeFunction("exchange", async (cmd, args) => {
    assert(["bootstrap", "action", "poll"].includes(cmd));
    if (cmd === "poll") {
      assert(!polling);
      polling = true;
      if (delay) await new Promise((done) => setTimeout(done, 120));
    }
    const response = await request(cmd, args);
    if (cmd !== "poll") return response;
    polling = false;
    const data = Buffer.from(response.bytes);
    return {
      bytes: data.toString("base64"),
      first: response.first,
      event: response.event,
    };
  });
  await page.addInitScript((look) => {
    localStorage.setItem("isds-desktop-v1", JSON.stringify({ look }));
    window.isTauri = true;
    window.__TAURI_INTERNALS__ = {
      invoke: async (cmd, args) => {
        const start = performance.now();
        const result = await window.exchange(cmd, args);
        if (cmd !== "poll") return result;
        const bytes = Uint8Array.from(atob(result.bytes), (c) =>
          c.charCodeAt(0),
        );
        const length = new DataView(bytes.buffer).getUint32(0, true);
        window.response = {
          header: JSON.parse(
            new TextDecoder().decode(bytes.slice(4, 4 + length)),
          ),
          size: bytes.length,
          view: args.view,
          first: result.first,
          event: result.event,
          start,
        };
        return bytes.buffer;
      },
    };
    const ctx = CanvasRenderingContext2D.prototype,
      clear = ctx.clearRect,
      text = ctx.fillText;
    ctx.clearRect = function (...args) {
      if (this.canvas.isConnected) {
        window.drawn = {
          ...window.response,
          labels: [],
          paint: performance.now(),
        };
        const frame = window.drawn;
        queueMicrotask(() => {
          if (window.cost)
            window.cost.push([
              performance.now() - frame.start,
              performance.now() - frame.paint,
            ]);
        });
      }
      return clear.apply(this, args);
    };
    ctx.fillText = function (t, x, y, ...args) {
      if (this.canvas.isConnected) window.drawn.labels.push([t, x, y]);
      return text.call(this, t, x, y, ...args);
    };
  }, look);
  await page.goto("http://localhost/");
  await page.evaluate(() => document.fonts.ready);
  const wait = (fn, arg) => page.waitForFunction(fn, arg);
  await wait(() => window.drawn?.header);
  const step = async (edge) => {
    const number = await page.evaluate(() => window.drawn.header.frame?.number);
    await request("step", { edge });
    await wait((n) => window.drawn.header.frame?.number !== n, number);
  };
  async function rate(mhz) {
    if (await page.evaluate((m) => window.drawn.header.rate === m * 1e6, mhz))
      return;
    if (width === 390) await page.click("#panel");
    await page.selectOption("#rate", String(mhz * 1e6));
    if (width === 390) await page.click("#panel");
    await wait((m) => window.drawn.header.rate === m * 1e6, mhz);
    assert.equal(await request("step", { edge: 7000 }), mhz * 1e6);
  }
  await page.click("#hide");
  if (!(await page.evaluate(() => window.drawn.header.frame))) await step(7000);
  if (mode === "cost") {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Performance.enable");
    const metrics = async () =>
      Object.fromEntries(
        (await cdp.send("Performance.getMetrics")).metrics.map((m) => [
          m.name,
          m.value,
        ]),
      );
    for (const mhz of [4, 48]) {
      await rate(mhz);
      await step(7000);
      for (const time of [200, 2000]) {
        await page.locator("#speed").press("Home");
        for (let i = 0; i < (time === 200 ? 3 : 6); i++)
          await page.locator("#speed").press("ArrowRight");
        await wait((t) => window.drawn.view.time_us === t, time);
        for (let i = 0; i < 3; i++) {
          const before = await metrics();
          await page.evaluate(() => {
            window.cost = [];
          });
          await wait(() => window.cost.length >= 100);
          const after = await metrics();
          const [timings, size] = await page.evaluate(() => [
            window.cost,
            window.drawn.size,
          ]);
          const stats = [0, 1]
            .map((j) => timings.map((x) => x[j]).sort((a, b) => a - b))
            .map((t) => [t[49], t[94]]);
          console.log(
            "cost",
            mhz,
            time,
            i,
            JSON.stringify({
              stats,
              size,
              cpu: after.TaskDuration - before.TaskDuration,
              heap: after.JSHeapUsedSize,
              nodes: after.Nodes,
            }),
          );
        }
      }
    }
    await page.close();
    return;
  }
  const shot = async (name) => {
    const state = await page.evaluate(() => window.drawn);
    console.log(
      width,
      look,
      name,
      state.header.frame?.number,
      state.event,
      state.header.status,
      state.header.frame?.pan,
      state.view,
    );
    await page.screenshot({
      path: resolve(out, `${width}-${look}-${name}.png`),
    });
  };
  if (!mode && width === 1280) {
    assert.equal(await page.locator("#float").count(), 0);
    await page.click("#gear");
    assert.equal(
      await page
        .locator("#weight,#intensity,#pattern,#style,#spacing,#type")
        .count(),
      0,
    );
    await shot("appearance");
    await page
      .getByRole("button", { name: "Measurements", exact: true })
      .click();
    assert.equal(
      await page.locator("#inset,#textSize,#rowGap,#opacity,#blur").count(),
      0,
    );
    await page.selectOption("#corner", "3");
    await page.selectOption("#columns", "1");
    await page.getByLabel("Label icons").uncheck();
    await page.getByLabel("Period", { exact: true }).check();
    await page.locator("#dock.float.top.right").waitFor();
    const style = await page
      .locator("#dock")
      .evaluate((el) =>
        ["--size", "--gap", "--opacity", "--inset", "--blur"].map((key) =>
          el.style.getPropertyValue(key),
        ),
      );
    assert.deepEqual(style, [
      "14px",
      "6px",
      look === "cyber" ? "80%" : "85%",
      "16px",
      "4px",
    ]);
    await shot("measurements");
    await page.getByRole("button", { name: "Reset measurements" }).click();
    assert.equal(await page.inputValue("#columns"), "2");
    assert.equal(await page.inputValue("#corner"), "0");
    await page.keyboard.press("Escape");
    assert(
      await page
        .locator("#gear")
        .evaluate((el) => el === document.activeElement),
    );
    // Two independent real packets bracket a deliberate pause in the scripted source.
    await rate(1);
    await step(7000);
    await page.waitForTimeout(150);
    await step(7000);
    await page.locator("#speed").press("End");
    for (let i = 0; i < 3; i++) await page.locator("#speed").press("ArrowLeft");
    await wait(() => window.drawn.header.frame.span === 1000000);
    const latest = await page.evaluate(() => window.drawn.header.frame);
    assert(latest.history.receipt && latest.history.duration > 166384);
    await shot("receipt-gap");
    await page.click("#reset");
    await wait(() => window.drawn.header.frame.span === 2000);
  }
  for (const mhz of [4, 16, 48]) {
    await rate(mhz);
    for (const k of mhz === 4 ? [7000] : [1, 7000, 16383]) {
      await step(k);
      const f = await page.evaluate(() => window.drawn);
      assert.equal(f.first, k);
      assert.equal(f.event, k);
      assert.equal(f.header.frame.rate, mhz * 1e6);
      const id = `${width}-${look}-${mhz}-${k}`;
      const png = await page.screenshot({ path: resolve(out, id + ".png") });
      const result = await page.evaluate(async (data) => {
        const img = new Image();
        img.src = "data:image/png;base64," + data;
        await img.decode();
        const canvas = document.querySelector("canvas"),
          rect = canvas.getBoundingClientRect(),
          w = canvas.clientWidth,
          h = canvas.clientHeight;
        const left = w < 550 ? 40 : 58,
          W = w - left - 22;
        const copy = document.createElement("canvas");
        copy.width = w;
        copy.height = h;
        const ctx = copy.getContext("2d");
        ctx.drawImage(img, -Math.round(rect.left), -Math.round(rect.top));
        const peaks = [];
        for (let lane = 0; lane < 2; lane++) {
          const color = getComputedStyle(document.body)
            .getPropertyValue(lane ? "--b" : "--a")
            .trim();
          ctx.fillStyle = color;
          ctx.fillRect(0, 0, 1, 1);
          const rgb = ctx.getImageData(0, 0, 1, 1).data;
          const top =
              h >= 320 ? 76 : document.body.dataset.look === "cyber" ? 48 : 38,
            half = Math.floor((h - 33 - top) / 2);
          const pixels = ctx.getImageData(
            left,
            top + lane * half,
            W,
            half,
          ).data;
          // Dashed capture boundaries in Lab are close to CH2's color.
          // Require a continuous stroke, independent of the expected column.
          const counts = Array(W).fill(0),
            run = Array(W).fill(0);
          for (let j = 0; j < pixels.length; j += 4) {
            const x = (j / 4) % W;
            run[x] =
              Math.max(
                ...[0, 1, 2].map((i) => Math.abs(pixels[j + i] - rgb[i])),
              ) < 65
                ? run[x] + 1
                : 0;
            counts[x] = Math.max(counts[x], run[x]);
          }
          const max = Math.max(...counts);
          peaks.push([counts.indexOf(max) + 0.5, max]);
        }
        return {
          left,
          W,
          w,
          peaks,
          marker: window.drawn.labels.find((l) => l[0] === "T"),
          labels: window.drawn.labels.map((l) => l[0]),
        };
      }, png.toString("base64"));
      const { span, pan, number } = f.header.frame;
      console.log(id, number, span, pan, f.view.width, JSON.stringify(result));
      assert.equal(result.w, f.view.width);
      if (mode === "base") continue;
      assert.equal(span, 2000);
      assert.equal(pan, 0);
      assert.equal(await page.innerText("#time"), "200 µs/div");
      assert(result.labels.includes("0 s"));
      assert.equal(result.labels.includes("view"), mhz !== 4);
      if (mhz === 48)
        assert.equal(result.labels.filter((x) => x === "No samples").length, 2);
      assert(Math.abs(f.header.frame.captureStart + k / mhz) < 1e-8);
      assert(
        Math.abs(
          result.W / 2 + result.left - f.labels.find((l) => l[0] === "0 s")[1],
        ) <= 1,
      );
      assert(Math.abs(result.marker[1] - result.left - result.W / 2) <= 1);
      for (const [x, n] of result.peaks)
        assert(
          n > 5 && Math.abs(x - result.W / 2) <= 1 + result.W / (2000 * mhz),
          id,
        );
    }
    if (!mode && mhz >= 16) {
      await step(7000);
      await page.click("#pause");
      await wait(() => window.drawn.header.held);
      await shot(`held${mhz}`);
      if (look === "cyber") {
        await page.setViewportSize(
          width === 1280
            ? { width: 1100, height: 660 }
            : { width: 390, height: 720 },
        );
        await wait(
          () =>
            window.drawn.view.width ===
            document.querySelector("canvas").clientWidth,
        );
        await shot(`reference${mhz}`);
        await page.setViewportSize({
          width,
          height: width === 390 ? 844 : 800,
        });
        await wait(
          () =>
            window.drawn.view.width ===
            document.querySelector("canvas").clientWidth,
        );
      }
      await page.click("#pause");
      await wait(() => !window.drawn.header.held);
    }
    if (!mode && mhz === 16) {
      await page.click("#record");
      await wait(() => window.drawn.header.recording);
      await step(7000);
    }
  }
  if (!mode) {
    await page.click("#record");
    await wait(
      () => !window.drawn.header.recording && window.drawn.header.saved.length,
    );
    await step(16384);
    await wait(() =>
      document.querySelector("#status").innerText.includes("No trigger"),
    );
    assert(
      !(await page.evaluate(() =>
        window.drawn.labels.some(([t]) => t === "T"),
      )),
    );
    await shot("miss");
    await step(7000);
    await page.click("#pause");
    await wait(() => window.drawn.header.held);
    const basis = await page.evaluate(() => window.drawn.header.basis);
    const canvas = page.locator("canvas"),
      box = await canvas.boundingBox();
    const left = width === 390 ? 40 : 58,
      W = box.width - left - 22;
    const x = Math.round(box.x + left + W / 2),
      y = Math.round(box.y + 18);
    async function drag(from, to, height) {
      await page.mouse.move(from, height);
      await page.mouse.down();
      await page.mouse.move(to, height, { steps: 5 });
      await page.mouse.up();
    }
    for (const sign of [1, -1]) {
      const dx = sign * Math.round(W * 0.04),
        pan = (dx * 2000) / W;
      await drag(x, x + dx, y);
      await wait(
        (p) => Math.abs(window.drawn.header.frame.pan - p) < 1e-6,
        pan,
      );
      await page.click("#minus");
      await wait(() => window.drawn.header.frame.span === 1000);
      const painted = await page.evaluate(() => window.drawn);
      assert(Math.abs(painted.header.frame.pan - pan) < 1e-6);
      assert(
        Math.abs(
          painted.labels.find((l) => l[0] === "T")[1] -
            left -
            W * (0.5 - pan / 1000),
        ) < 1,
      );
      await shot(`pan${sign}`);
      if (sign > 0) await page.mouse.dblclick(x, y);
      else await canvas.press("Home");
      await wait(() => window.drawn.header.frame.pan === 0);
      await page.click("#plus");
      await wait(() => window.drawn.header.frame.span === 2000);
    }
    delay = true;
    for (let i = 0; i < 3; i++) await page.click("#minus");
    await wait(() => window.drawn.header.frame.span === 200);
    delay = false;
    const dx = Math.round(W * 0.36);
    await drag(x, x + dx, y);
    await wait(
      (p) => Math.abs(window.drawn.header.frame.pan - p) < 1e-6,
      (dx * 16384) / 48 / W,
    );
    assert(
      !(await page.evaluate(() =>
        window.drawn.labels.some(([t]) => t === "T"),
      )),
    );
    await shot("partial");
    await canvas.press("Home");
    await wait(() => window.drawn.header.frame.pan === 0);
    const scales = [
      20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000,
      200000, 500000, 1000000,
    ];
    for (const time of scales.slice(1)) {
      await page.click("#plus");
      await wait((t) => window.drawn.header.frame.span === t * 10, time);
      assert.equal(
        await page.innerText("#time"),
        (time < 1000
          ? `${time} µs`
          : time < 1e6
            ? `${time / 1000} ms`
            : "1 s") + "/div",
      );
    }
    await page.click("#plus");
    assert.equal(await page.inputValue("#speed"), "14");
    const long = await page.evaluate(() => window.drawn);
    assert(long.header.frame.history.receipt);
    assert(long.labels.some(([t]) => t.startsWith("-") && t.endsWith(" s")));
    assert(
      Math.abs(
        long.labels.find(([t]) => t === "T")[1] -
          left -
          W * (1 - (16384 - 7000) / 48 / 1e7),
      ) < 1,
    );
    await page.click("#cursor");
    await wait(() => document.querySelector("#delta").innerText === "Δ 3 s");
    await shot("largest");
    await page.click("#cursor");
    if (await page.isVisible("#speed")) {
      await page.locator("#speed").press("Home");
      await page.click("#minus");
      assert.equal(await page.inputValue("#speed"), "0");
      await page.locator("#speed").press("End");
      await wait(() => window.drawn.header.frame.span === 10000000);
    }
    for (const time of scales.slice(3, -1).reverse()) {
      await page.click("#minus");
      await wait((t) => window.drawn.header.frame.span === t * 10, time);
    }
    await wait(() => window.drawn.header.frame.span === 2000);
    await page.click("#cursor");
    await wait(() => document.querySelector("#delta").innerText === "Δ 600 µs");
    const px = (f) => Math.round(box.x + left + f * W);
    for (const [from, to] of [
      [0.35, 0.41],
      [0.65, 0.6],
    ])
      await drag(px(from), px(to), Math.round(box.y + box.height / 2));
    const delta = parseFloat((await page.innerText("#delta")).slice(2));
    assert(Math.abs(delta - ((px(0.6) - px(0.41)) * 2000) / W) < 0.051, delta);
    await shot("dragged");
    await page.click("#cursor");
    assert.equal(await page.evaluate(() => window.drawn.header.basis), basis);
    await page.click("#library");
    await page
      .locator("#clips button")
      .filter({ hasText: "View " })
      .first()
      .click();
    await wait(
      () =>
        window.drawn.header.player && window.drawn.header.frame?.rate === 16e6,
    );
    await shot("replay16");
    await page.locator('[aria-label="Frame"]').press("End");
    await wait(() => window.drawn.header.frame?.rate === 48e6);
    assert.equal(
      await page.evaluate(() => window.drawn.header.frame.hit),
      false,
    );
    await shot("replay48");
    await page.getByText("Live", { exact: true }).click();
    await wait(() => !window.drawn.header.player && window.drawn.header.held);
    await page.click("#pause");
    await wait(() => !window.drawn.header.held);
  }
  await page.close();
}
