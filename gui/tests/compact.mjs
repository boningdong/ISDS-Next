import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { resolve } from "node:path";

// Sample the composited page, excluding the navigator, legend, axes and tags.
// A nonempty backing store alone also passes for an obscured or grid-only plot.
async function visiblePlot(page, output, name) {
  await page.evaluate(
    () =>
      new Promise((done) =>
        requestAnimationFrame(() => requestAnimationFrame(done)),
      ),
  );
  const png = await page.screenshot({
    path: resolve(output, name + ".png"),
    scale: "css",
  });
  const result = await page.evaluate(async (data) => {
    const image = new Image();
    image.src = `data:image/png;base64,${data}`;
    await image.decode();
    const screen = document.createElement("canvas");
    screen.width = image.width;
    screen.height = image.height;
    const ctx = screen.getContext("2d");
    ctx.drawImage(image, 0, 0);
    const canvas = document.querySelector("canvas");
    if (
      !document.querySelector("footer button") ||
      !window.latest.recording ||
      !window.latest.held
    )
      throw Error("Lost AI, recording or hold during layout check");
    const b = canvas.getBoundingClientRect();
    const style = getComputedStyle(canvas);
    const top = parseFloat(style.getPropertyValue("--plot-top"));
    const bottom = parseFloat(style.getPropertyValue("--plot-bottom"));
    const height = b.height - top - bottom;
    const colors = ["--a", "--b"].map((key) =>
      style
        .getPropertyValue(key)
        .trim()
        .slice(1)
        .match(/../g)
        .map((hex) => parseInt(hex, 16)),
    );
    const pixels = ctx.getImageData(
      b.x + 64,
      b.y + top,
      b.width - 164,
      height,
    ).data;
    const counts = colors.map((rgb) => {
      let count = 0;
      for (let i = 0; i < pixels.length; i += 4)
        if (rgb.every((v, j) => Math.abs(v - pixels[i + j]) < 45)) count++;
      return count;
    });
    for (const selector of [
      "#pause",
      "#record",
      "#single",
      "#info summary",
      "footer button",
      "#measurements",
      "#summary span",
    ]) {
      for (const element of document.querySelectorAll(selector)) {
        const r = element.getBoundingClientRect();
        if (
          !r.width ||
          r.right > innerWidth + 0.5 ||
          r.bottom > innerHeight + 0.5 ||
          !element.contains(
            document.elementFromPoint(
              r.left + r.width / 2,
              r.top + r.height / 2,
            ),
          )
        )
          throw Error("obscured " + selector);
      }
    }
    return {
      height,
      canvas: b.height,
      counts,
      spectrum: window.latest.frame.spectrum,
    };
  }, png.toString("base64"));
  console.log(name, result);
  assert(
    result.height >= 24 &&
      (result.spectrum
        ? Math.max(...result.counts) > 2
        : Math.min(...result.counts) > 8),
    name,
  );
}

async function upperGuide(page, output) {
  const canvas = page.locator("canvas");
  const box = await canvas.boundingBox();
  const held = await page.evaluate(() => [
    window.latest.frame.number,
    window.latest.frame.pan,
  ]);
  // Observe the actual painted marker, including its background and padding.
  await canvas.evaluate((c) => {
    const ctx = c.getContext("2d");
    const { roundRect, fillText } = ctx;
    let rect;
    ctx.roundRect = function (...args) {
      rect = args.slice(0, 4);
      return roundRect.apply(this, args);
    };
    ctx.fillText = function (label, ...args) {
      if (label.startsWith("Next ")) c.guide = { label, rect };
      return fillText.call(this, label, ...args);
    };
  });
  for (const [y, level] of [
    [26, "3.20"],
    [25, "3.60"],
    [27, "2.80"],
    [30, "1.50"],
  ]) {
    await page.mouse.move(box.x + 70, box.y + y);
    await page.mouse.down();
    await page.mouse.move(box.x + 110, box.y + y, { steps: 4 });
    await page.mouse.up();
    await page.waitForFunction(
      (level) =>
        document.querySelector("canvas").guide?.label === `Next ${level} V`,
      level,
    );
    const bounds = await canvas.evaluate((c) => {
      const [x, y, w, h] = c.guide.rect;
      const plot = c.getBoundingClientRect();
      const button = document
        .querySelector("#measurements")
        .getBoundingClientRect();
      return {
        left: plot.left + x,
        right: plot.left + x + w,
        top: plot.top + y,
        bottom: plot.top + y + h,
        valuesLeft: button.left,
        valuesBottom: button.bottom,
      };
    });
    console.log("guide", level, bounds);
    await page.screenshot({ path: resolve(output, `guide-${level}.png`) });
    assert(
      bounds.right < bounds.valuesLeft || bounds.top > bounds.valuesBottom,
    );
    assert(Math.abs((bounds.top + bounds.bottom) / 2 - box.y - y) < 0.5);
    assert.deepEqual(
      await page.evaluate(() => [
        window.latest.frame.number,
        window.latest.frame.pan,
      ]),
      held,
    );
    const footer = await page.locator("#summary").innerText();
    assert(footer.includes("0.50 V") && footer.includes(level + " V"));
  }
  await canvas.evaluate((c) => {
    const ctx = c.getContext("2d");
    delete ctx.roundRect;
    delete ctx.fillText;
    delete c.guide;
  });
}

async function gestures(page, output, mode) {
  const canvas = page.locator("canvas");
  const state = () =>
    page.evaluate(() => [
      window.latest.frame.number,
      window.latest.frame.pan,
      document.querySelector("#summary").textContent,
    ]);
  const start = async () => {
    const r = await canvas.boundingBox();
    await page.mouse.move(r.x + 70, r.y + 9);
    await page.mouse.down();
    return r;
  };
  const finish = async (r) => {
    await page.mouse.move(r.x + 110, r.y + 9, { steps: 4 });
    await page.mouse.up();
    await page.waitForTimeout(250);
  };
  await page.evaluate(() => {
    document
      .querySelector("canvas")
      .addEventListener(
        "pointerdown",
        (e) => (window.lastPointer = e.pointerId),
      );
  });
  const captured = () =>
    canvas.evaluate((c) => c.hasPointerCapture(window.lastPointer));
  const before = await state();
  for (const action of [
    "disclosure",
    "landscape",
    "portrait",
    "resize",
    "undrawable",
  ]) {
    const r = await start();
    assert(await captured(), action);
    if (action === "disclosure")
      await page.locator("#info summary").press("Space");
    if (action === "resize")
      await page.setViewportSize({ width: 390, height: 341 });
    if (action === "landscape")
      await page.setViewportSize({ width: 844, height: 390 });
    if (action === "portrait")
      await page.setViewportSize({ width: 390, height: 844 });
    if (action === "undrawable")
      await canvas.evaluate((c) => (c.style.height = "18px"));
    await page.waitForFunction(
      () =>
        !document.querySelector("canvas").hasPointerCapture(window.lastPointer),
    );
    await finish(r);
    assert.deepEqual(await state(), before);
  }
  const tiny = await start();
  assert.equal(await captured(), false);
  await finish(tiny);
  assert.deepEqual(await state(), before);
  await canvas.evaluate((c) => c.style.removeProperty("height"));
  await page.waitForFunction(
    () => document.querySelector("canvas").clientHeight >= 76,
  );
  await page.locator("#measurements").press("Enter");
  await page.locator("canvas").waitFor({ state: "hidden" });
  await page.screenshot({ path: resolve(output, mode + "-values.png") });
  await page.mouse.move(tiny.x + 70, tiny.y + 9);
  await page.mouse.down();
  await finish(tiny);
  assert.deepEqual(await state(), before);
  await page.getByRole("button", { name: "Back to plot" }).press("Enter");
  await canvas.waitFor();
  await page.waitForTimeout(200);
  const drawn = await start();
  assert(await captured());
  await finish(drawn);
  assert((await state())[1] > before[1]);
  console.log(
    "Cancelled active drags on disclosure, resize and empty surface; restored visible pan",
    await state(),
  );
}

export async function checkCompact(page, home, output) {
  page.setDefaultTimeout(8000);
  const m = spawn(
    resolve(process.env.CARGO_TARGET_DIR, "debug/isds"),
    ["mcp", "--simulate"],
    {
      cwd: home,
      env: { ...process.env, HOME: home, CFFIXED_USER_HOME: home },
      stdio: ["pipe", "pipe", "inherit"],
    },
  );
  const lines = createInterface({ input: m.stdout })[Symbol.asyncIterator]();
  let id = 0;
  async function rpc(method, params) {
    const notify = method.startsWith("notifications");
    m.stdin.write(
      JSON.stringify({
        jsonrpc: "2.0",
        id: notify ? undefined : ++id,
        method,
        params,
      }) + "\n",
    );
    if (!notify) return JSON.parse((await lines.next()).value).result;
  }
  const tool = async (name, args = {}) =>
    (await rpc("tools/call", { name, arguments: args })).structuredContent;
  try {
    await rpc("initialize", {
      clientInfo: { name: "layout", version: "1" },
      protocolVersion: "2025-06-18",
      capabilities: {},
    });
    await rpc("notifications/initialized", {});
    const owner = await tool("status");
    await page.getByText("Simulator", { exact: true }).click();
    await page.waitForFunction(() => window.latest?.frame?.hit);
    assert.equal(await page.evaluate(() => window.latest.owner), false);
    await page.locator("#single").click();
    await page.waitForFunction(() => window.latest.held);
    const level = page.getByRole("slider", {
      name: "Trigger level",
      exact: true,
    });
    for (let i = 0; i < 10; i++) await level.press("ArrowUp");
    await page.locator("#record").click();
    await page.waitForFunction(() => window.latest.recording);
    const sizes = [
      [360, 340],
      [361, 341],
      [390, 340],
      [390, 357],
      [390, 358],
      [390, 359],
      [390, 439],
      [390, 440],
      [390, 441],
      [430, 359],
      [431, 360],
      [478, 420],
      [479, 420],
      [539, 361],
      [540, 379],
      [620, 380],
      [621, 381],
      [719, 439],
      [720, 440],
      [760, 441],
      [767, 340],
      [768, 340],
      [844, 390],
      [390, 844],
      [920, 480],
      [921, 481],
    ];
    for (const mode of ["Scope", "Spectrum"]) {
      await page.getByRole("button", { name: mode, exact: true }).click();
      await page.waitForFunction(
        (s) => window.latest.frame.spectrum === s,
        mode === "Spectrum",
      );
      for (const open of [false, true]) {
        // Each matrix gets its own grant. A full run on a busy host can
        // exceed the 30-second lease; status reads never extend it.
        const current = await tool("status");
        assert.equal(current.session, owner.session);
        await tool("claim", { session: current.session, epoch: current.epoch });
        await page.locator("footer button").waitFor();
        const summary = page.locator("#info summary");
        if ((await page.locator("#info").evaluate((e) => e.open)) !== open)
          await summary.press("Enter");
        for (const [width, height] of sizes) {
          await page.setViewportSize({ width, height });
          await visiblePlot(page, output, `${mode}-${open}-${width}-${height}`);
        }
        if (open) {
          await page.setViewportSize({ width: 360, height: 340 });
          await page.waitForTimeout(200);
          if (mode === "Scope") await upperGuide(page, output);
          await gestures(page, output, mode);
        }
        await page.locator("footer button").click();
        await page.waitForFunction(() => window.latest.ai === "0");
      }
    }
    await page.getByRole("button", { name: "Scope", exact: true }).click();
    await page.waitForFunction(() => !window.latest.frame.spectrum);
    assert(
      await page.evaluate(() => window.latest.recording && window.latest.held),
    );
    await page.locator("#record").click();
    await page.waitForFunction(() => !window.latest.recording);
    assert(
      await page.evaluate(
        () => window.latest.saved[0]?.frames > 0 && !window.latest.failure,
      ),
    );
    console.log(
      "Reclaimed and saved",
      await page.evaluate(() => window.latest.saved),
    );
  } finally {
    m.stdin.end();
  }
}
