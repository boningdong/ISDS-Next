import assert from "node:assert/strict";
import { resolve } from "node:path";

const widths = [1280, 1051, 1050, 920, 760, 720, 719, 620, 390, 360];
async function checkPixels(page, output, name, selectors) {
  const boxes = await page.evaluate((selectors) => {
    const footer = document.querySelector("footer").getBoundingClientRect();
    const result = [];
    for (const selector of selectors) {
      const nodes = document.querySelectorAll(selector);
      if (!nodes.length) throw Error(selector);
      for (const node of nodes) {
        const { left, top, right, bottom, width, height } =
          node.getBoundingClientRect();
        if (
          !width ||
          !height ||
          left < 0 ||
          right > innerWidth + 0.5 ||
          bottom > innerHeight + 0.5 ||
          top < footer.top ||
          bottom > footer.bottom + 0.5 ||
          node.scrollWidth > node.clientWidth + 1 ||
          !node.contains(
            document.elementFromPoint(left + width / 2, top + height / 2),
          )
        ) {
          throw Error(
            `${innerWidth}: ${node.innerText} outside footer ${[left, top, right, bottom]}`,
          );
        }
        result.push([left, top, width, height, node.innerText]);
      }
    }
    return result;
  }, selectors);
  const image = await page.screenshot({
    path: resolve(output, name + ".png"),
    scale: "css",
  });
  // Inspect real screenshot pixels inside each label, excluding focus borders.
  await page.evaluate(
    async ({ png, boxes }) => {
      const img = new Image();
      img.src = `data:image/png;base64,${png}`;
      await img.decode();
      const canvas = document.createElement("canvas");
      canvas.width = img.width;
      canvas.height = img.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(img, 0, 0);
      for (const [x, y, w, h, text] of boxes) {
        const data = ctx.getImageData(x + 2, y + 2, w - 4, h - 4).data;
        const values = [];
        for (let i = 0; i < data.length; i += 4)
          values.push((data[i] + data[i + 1] + data[i + 2]) / 3);
        if (Math.max(...values) - Math.min(...values) < 35)
          throw Error(`No visible ink: ${text}`);
      }
    },
    { png: image.toString("base64"), boxes },
  );
  console.log(name, boxes.map((b) => b[4]).join(" | "));
}

export async function checkFooter(page, output) {
  page.setDefaultTimeout(8000);
  await page.getByText("Simulator", { exact: true }).click();
  await page.waitForFunction(() => window.latest?.frame?.hit);
  await page.locator("#single").click();
  await page.waitForFunction(() => window.latest.held);
  const level = page.getByRole("slider", {
    name: "Trigger level",
    exact: true,
  });
  for (let i = 0; i < 10; i++) await level.press("ArrowUp");
  await page.locator("#summary[data-edited=true]").waitFor();
  assert.match(
    await page.locator("#summary").textContent(),
    /Held: Single.*0.50 V.*Next:.*1.50 V/,
  );
  for (const width of widths) {
    await page.setViewportSize({ width, height: 800 });
    await checkPixels(page, output, `held-${width}`, [
      "#status",
      "#summary span",
    ]);
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator(".device").click();
  await page.locator(".empty").waitFor();
  // Only the rendered metadata is synthetic. Rust stays on the simulator.
  await page.evaluate(() => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      const result = await invoke(cmd, args);
      if (cmd === "connect") return { ...result, source: "Device" };
      if (cmd !== "poll" || !window.latest.frame || !window.qualify)
        return result;
      const h = structuredClone(window.latest);
      Object.assign(h.frame, {
        length: 16384,
        total: 16384e6 / h.frame.rate,
        estimated: true,
        unknown: true,
        continuity: "Unknown",
        number: "18446744073709551614",
      });
      Object.assign(h, {
        received: "18446744073709551613",
        recording: !!window.busyFooter,
        ai: window.busyFooter ? "18446744073709551612" : "0",
      });
      const header = new TextEncoder().encode(JSON.stringify(h));
      const traces = new Uint8Array(
        result,
        4 + new DataView(result).getUint32(0, true),
      );
      const bytes = new Uint8Array(4 + header.length + traces.length);
      new DataView(bytes.buffer).setUint32(0, header.length, true);
      bytes.set(header, 4);
      bytes.set(traces, 4 + header.length);
      return bytes.buffer;
    };
  });
  await page.getByText("Simulator", { exact: true }).click();
  await page
    .locator("#status")
    .filter({ hasText: "Device · Running" })
    .waitFor();
  await page.evaluate(() => (window.qualify = true));
  await page.getByText("Estimated V ×1", { exact: true }).waitFor();
  for (const width of widths) {
    await page.setViewportSize({ width, height: 800 });
    await checkPixels(page, output, `device-${width}`, [
      "#status",
      "#info summary span",
    ]);
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.locator("#single").click();
  await page.waitForFunction(() => window.latest.held);
  await level.press("End");
  await page.locator("#summary[data-edited=true]").waitFor();
  await page.evaluate(() => (window.busyFooter = true));
  await page.locator("footer button").waitFor();
  const summary = page.locator("#info summary");
  await summary.press("Space");
  await page.locator("#info[open]").waitFor();
  const id = await page.locator("#instance").textContent();
  assert.equal(
    id,
    "Session " + (await page.evaluate(() => window.latest.basis.split(":")[0])),
  );
  for (const width of widths) {
    await page.setViewportSize({ width, height: 800 });
    const footer = await page.locator("footer").innerText();
    for (const label of [
      "Recording",
      "Estimated V ×1",
      "Nominal time",
      "Continuity unknown",
      "Reclaim",
      id,
      "Received 18446744073709551613",
      "Capture #18446744073709551614",
    ])
      assert(footer.includes(label), label);
    await checkPixels(page, output, `qualified-${width}`, [
      "#status",
      "#info summary span",
      ".progress span",
      "footer button",
      "#summary span",
    ]);
  }
  await summary.press("Enter");
  await page.locator("#info:not([open])").waitFor();
  assert.equal(await page.evaluate(() => window.latest.held), true);
  await page.setViewportSize({ width: 1280, height: 800 });
  await summary.press("Enter");
  for (const look of ["space", "cyber", "lab"]) {
    for (const theme of [
      "orbit",
      "paper",
      "silver",
      "arc",
      "tungsten",
      "graphite",
    ]) {
      await page.locator("#gear").click();
      await page.locator(`#looks button[data-look=${look}]`).click();
      await page.locator(`#themes button[data-id=${theme}]`).click();
      await page.keyboard.press("Escape");
      assert.equal(await page.locator("#instance").textContent(), id);
      await checkPixels(page, output, `${look}-${theme}`, [
        "#status",
        "#info summary span",
        ".progress span",
        "footer button",
        "#summary span",
      ]);
    }
  }
}
