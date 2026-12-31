// node tests/rates.mjs MARKED_PACKET_HOME BUILT_FRONTEND NEW_OUTPUT
import assert from "node:assert/strict";
import { readFileSync, existsSync, mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { createHash } from "node:crypto";
import { chromium } from "playwright";

const [home, dist, out] = process.argv.slice(2);
assert(existsSync(resolve(home, "isds-offline.fixture")));
assert(existsSync(resolve(process.env.HOME, "isds-offline.fixture")));
mkdirSync(out, { mode: 0o700 });
const json = (name) => JSON.parse(readFileSync(resolve(home, `${name}.json`)));
const browser = await chromium.launch({
  channel: "chrome",
  chromiumSandbox: true,
});
console.log(browser.version());
const overlaps = [];
try {
  for (const width of [1280, 390])
    for (const look of ["space", "lab", "cyber"]) {
      await run(width, look);
    }
  assert.deepEqual(overlaps, [], "Measurements obscures time labels");
} finally {
  await browser.close();
}

async function run(width, look) {
  const page = await browser.newPage({
    viewport: { width, height: width === 390 ? 844 : 800 },
    serviceWorkers: "block",
  });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const path = resolve(
      dist,
      "." + (url.pathname === "/" ? "/index.html" : url.pathname),
    );
    if (
      url.origin !== "http://localhost" ||
      !path.startsWith(resolve(dist) + "/") ||
      !existsSync(path)
    ) {
      errors.push(url.href);
      return route.abort();
    }
    return route.fulfill({ path });
  });
  const session = json("bootstrap");
  await page.addInitScript(
    ({ look, session }) => {
      localStorage.setItem("isds-desktop-v1", JSON.stringify({ look }));
      const ctx = CanvasRenderingContext2D.prototype;
      const clear = ctx.clearRect,
        fill = ctx.fillText;
      ctx.clearRect = function (...args) {
        if (this.canvas.isConnected) window.ticks = [];
        return clear.apply(this, args);
      };
      ctx.fillText = function (text, x, y, ...args) {
        if (
          this.canvas.isConnected &&
          y > this.canvas.clientHeight - 32 &&
          / (µs|ms|s)$/.test(text)
        ) {
          const rect = this.canvas.getBoundingClientRect();
          const m = this.measureText(text);
          if (
            x - m.actualBoundingBoxLeft < 0 ||
            x + m.actualBoundingBoxRight > rect.width
          )
            throw Error(`clipped ${text}`);
          window.ticks.push([
            text,
            rect.x + x - m.actualBoundingBoxLeft,
            rect.y + y - m.actualBoundingBoxAscent,
            m.actualBoundingBoxLeft + m.actualBoundingBoxRight,
            m.actualBoundingBoxAscent + m.actualBoundingBoxDescent,
          ]);
          window.painted = window.packet;
        }
        return fill.call(this, text, x, y, ...args);
      };
      window.actions = [];
      window.isTauri = true;
      window.__TAURI_INTERNALS__ = {
        invoke: async (cmd, args) => {
          if (cmd === "bootstrap") return session;
          if (cmd === "action") {
            window.actions.push(args.action);
            return session;
          }
          if (cmd !== "poll" || args.generation !== session.generation)
            throw Error(cmd);
          window.view = args.view;
          window.packet = window.fixture.name;
          return window.fixture.bytes.slice(0);
        },
      };
    },
    { look, session },
  );
  let current;
  async function load(name, first = false) {
    const data = readFileSync(resolve(home, name + ".bin"));
    current = JSON.parse(data.subarray(4, 4 + data.readUInt32LE(0)));
    const fixture = { name, bytes: data.toString("base64") };
    const install = ({ name, bytes }) => {
      window.fixture = {
        name,
        bytes: Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0)).buffer,
      };
    };
    if (first) {
      await page.addInitScript(install, fixture);
      await page.goto("http://localhost/");
      await page.evaluate(() => document.fonts.ready);
    } else await page.evaluate(install, fixture);
    await page.waitForFunction((name) => window.packet === name, name);
    await page.waitForFunction(
      ({ rate, held }) =>
        Number(document.querySelector("#rate")?.value) === rate &&
        document
          .querySelector("#pause")
          ?.textContent.includes(held ? "Run" : "Pause"),
      current,
    );
    console.log(
      width,
      look,
      name,
      current.basis,
      current.frame.number,
      current.frame.rate,
      createHash("sha256").update(data).digest("hex"),
    );
  }
  async function act(name, fn) {
    await fn();
    await page.waitForFunction(() => window.actions.length);
    const actual = await page.evaluate(() => window.actions.shift());
    assert.deepEqual(actual, json(name));
    console.log("action", actual);
  }
  const click = (selector) => page.locator(selector).click();
  async function panel(open) {
    if (
      width === 390 &&
      (await page.locator("#panel").getAttribute("aria-pressed")) !==
        String(open)
    )
      await click("#panel");
  }
  async function shot(name, controls = false, axis = false) {
    if (axis)
      await page.waitForFunction(() => window.painted === window.fixture.name);
    const boxes = await page.evaluate(
      ({ controls, look }) => {
        if (document.body.dataset.look !== look) throw Error("look");
        const selectors = controls
          ? ["#rate"]
          : [
              "#status",
              "#info summary > span",
              "#info:not(details) > span",
              "#reset",
              "#pause",
              "#summary[data-edited=true] span",
              "footer button",
            ];
        return [...document.querySelectorAll(selectors.join(","))].map((el) => {
          const { x, y, width: w, height: h } = el.getBoundingClientRect();
          const text = el.selectedOptions?.[0]?.textContent ?? el.innerText;
          if (
            !w ||
            !h ||
            x < 0 ||
            y < 0 ||
            x + w > innerWidth + 0.5 ||
            y + h > innerHeight + 0.5 ||
            el.scrollWidth > el.clientWidth + 1 ||
            el.scrollHeight > el.clientHeight + 1 ||
            !el.contains(document.elementFromPoint(x + w / 2, y + h / 2))
          )
            throw Error(`hidden ${text}: ${[x, y, w, h]}`);
          return [text, x, y, w, h];
        });
      },
      { controls, look },
    );
    const text = boxes.map((b) => b[0]).join("|");
    if (controls) assert.equal(text, `${current.rate / 1e6} MSa/s`);
    else {
      assert(
        text.includes(`Shown request: ${current.frame.rate / 1e6} MSa/s`) &&
          text.includes("Nominal time") &&
          text.includes("Continuity unknown"),
        text,
      );
      assert.equal(
        text.includes("possible block gaps"),
        current.frame.rate === 48e6,
      );
      assert.equal(
        text.includes("Possible sample gaps"),
        current.frame.rate > 1e6 && current.frame.rate < 48e6,
      );
      if (current.previous && !current.player)
        assert(
          text.includes(
            `${current.awaiting ? "Awaiting" : "Selected"}: ${current.rate / 1e6} MSa/s`,
          ),
        );
    }
    const png = await page.screenshot({
      path: resolve(out, `${width}-${look}-${name}.png`),
      animations: "disabled",
    });
    if (axis) {
      // A partially covered glyph can still pass the screenshot contrast check.
      const { ticks, dock } = await page.evaluate(() => ({
        ticks: window.ticks,
        dock: document
          .querySelector("#dock.float")
          .getBoundingClientRect()
          .toJSON(),
      }));
      assert(dock.width > 0 && dock.height > 0);
      console.log("axis", width, look, name, JSON.stringify(dock));
      const half =
        5 * (name.startsWith("held") ? 200 : Number(name.split("-").at(-1)));
      assert(ticks.length >= 3);
      ticks.forEach(([label, x, y, w, h], i) => {
        const expected =
          (half === 10000 ? 8192 / (current.frame.rate / 1e6) - half : 0) +
          half *
            (ticks.length === 5
              ? [-1, -0.6, 0, 0.6, 1][i]
              : (2 * i) / (ticks.length - 1) - 1);
        const n = parseFloat(label) * (label.endsWith("ms") ? 1000 : 1);
        assert(Math.abs(n - expected) <= 0.51, `${label} expected ${expected}`);
        assert(
          x >= 0 &&
            y > 0 &&
            x + w <= width &&
            (!i || ticks[i - 1][1] + ticks[i - 1][3] < x),
        );
        if (
          x < dock.right &&
          x + w > dock.left &&
          y < dock.bottom &&
          y + h > dock.top
        )
          overlaps.push({
            width,
            look,
            name,
            label,
            x,
            y,
            w,
            h,
            bottom: dock.bottom,
          });
        boxes.push([label, x, y, w, h]);
      });
    }
    const contrast = await page.evaluate(
      async ({ boxes, png }) => {
        const img = new Image();
        img.src = `data:image/png;base64,${png}`;
        await img.decode();
        const canvas = document.createElement("canvas");
        canvas.width = img.width;
        canvas.height = img.height;
        const ctx = canvas.getContext("2d");
        ctx.drawImage(img, 0, 0);
        return boxes.map(([label, x, y, w, h]) => {
          const data = ctx.getImageData(x + 1, y + 1, w - 2, h - 2).data;
          let lo = 255,
            hi = 0;
          for (let i = 0; i < data.length; i += 4) {
            const v = (data[i] + data[i + 1] + data[i + 2]) / 3;
            lo = Math.min(lo, v);
            hi = Math.max(hi, v);
          }
          if (hi - lo < 35) throw Error(`no ink: ${label}`);
          return Math.round(hi - lo);
        });
      },
      { boxes, png: png.toString("base64") },
    );
    console.log(name, JSON.stringify({ boxes, contrast }));
  }
  await load("start", true);
  await click("#hide");
  await panel(true);
  assert.deepEqual(
    await page.locator("#rate option").allTextContents(),
    [1, 4, 8, 16, 48].map((n) => n + " MSa/s"),
  );
  await shot("default", true);
  for (const [i, mhz] of [4, 8, 16, 48, 1, 48, 1].entries()) {
    if (i >= 5) {
      await panel(false);
      await act(`pause${i}`, () => click("#pause"));
      await load(`paused${i}`);
    }
    await panel(i !== 4);
    await act(`rate${i}`, () =>
      i === 4
        ? click("#reset")
        : page.locator("#rate").selectOption(String(mhz * 1e6)),
    );
    await load(`pending${i}`);
    assert(await page.locator("#rate").isDisabled());
    await panel(false);
    await shot(`pending${i}`);
    await load(`old${i}`);
    if (i >= 5) {
      await load(`held${i}`);
      await shot(`held${i}`, false, true);
      await act(`resume${i}`, () => click("#pause"));
    }
    await load(`shown${i}`);
    await panel(true);
    await shot(`selected${i}`, true);
    await panel(false);
    await shot(`shown${i}`);
    await click("#cursor");
    const delta = await page.locator("#delta").innerText();
    const expected = 600;
    assert(Math.abs(parseFloat(delta.slice(2)) - expected) < 0.051, delta);
    console.log("cursor", mhz, delta);
    await click("#cursor");
    if (i === 3 || i === 4) {
      for (const [direction, times] of [
        ["Increase", [500, 1000, 2000]],
        ["Decrease", [1000, 500, 200, 100, 50, 20]],
        ["Increase", [50, 100, 200]],
      ]) {
        for (const time of times) {
          await click(`[aria-label="${direction} timebase"]`);
          await page.waitForFunction((t) => window.view.time_us === t, time);
          await load(`shown${i}${time === 200 ? "" : "-" + time}`);
          if (time === 20 || time === 2000)
            await shot(`axis${i}-${time}`, false, true);
        }
      }
    }
  }
  await load("crowded");
  await panel(true);
  await page
    .getByRole("slider", { name: "Trigger level", exact: true })
    .press("ArrowUp");
  await panel(false);
  await page.locator("#summary[data-edited=true]").waitFor();
  await shot("crowded");
  await act("reclaim", () => click("footer button"));
  await load("reclaimed");
  for (const rate of [48, 1]) {
    await load(`replay${rate}`);
    await panel(true);
    assert(await page.locator("#rate").isDisabled());
    await shot(`recorded${rate}`, true);
    await panel(false);
    await shot(`replay${rate}-200`, false, true);
  }
  assert.deepEqual(errors, []);
  await page.close();
}
