(async () => {
  const stage = (name) => window.__TAURI_INTERNALS__.invoke("stage", { name });
  window.addEventListener("error", (e) =>
    stage(`window error ${e.message} ${e.error?.stack}`),
  );
  window.addEventListener("unhandledrejection", (e) =>
    stage(`rejected ${e.reason} ${e.reason?.stack}`),
  );
  const delay = (ms) => new Promise((done) => setTimeout(done, ms));
  const get = (selector) => document.querySelector(selector);
  const wait = async (name, match) => {
    const until = performance.now() + 8000;
    while (!match()) {
      if (performance.now() > until) throw Error(name + " timed out");
      await delay(25);
    }
    await stage(name);
  };
  try {
    await stage(
      `visibility ${document.visibilityState} focus ${document.hasFocus()}`,
    );
    if (await stage("begin")) {
      await wait(
        "cold file",
        () =>
          get("#status")?.innerText.includes("Recorded") &&
          get("#groups")?.innerText.includes("3.30 V"),
      );
      get(".transport button:last-child").click();
      await wait("closed file", () =>
        get(".empty")?.innerText.includes("Offline file mode"),
      );
      get(".empty button").click();
      await wait("picker reopened", () =>
        get("#groups")?.innerText.includes("3.30 V"),
      );
      return stage("quit");
    }
    if (await stage("failure test")) {
      const recovering = await stage("after failure");
      await wait(recovering ? "error visible" : "start failure test", () =>
        get(".empty")?.textContent.includes(
          recovering
            ? "Shutdown failed: fixture finalization error"
            : "Device disabled",
        ),
      );
      get(".empty button:nth-child(2)").click();
      await wait(recovering ? "restart after fault" : "host before fault", () =>
        get("#groups")?.innerText.includes("3.30 V"),
      );
      if (!recovering) return stage("fault");
      get("#record").click();
      await wait("record on quit", () =>
        get("#status").innerText.includes("Recording"),
      );
      await stage("claim");
      await wait("peer on quit", () =>
        get("footer button")?.innerText.includes("Reclaim"),
      );
      return stage("quit");
    }
    if (await stage("reloaded")) {
      await wait(
        "retained recording and AI",
        () =>
          get("#status")?.innerText.includes("Recording") &&
          get("footer button")?.innerText.includes("Reclaim"),
      );
      if (document.body.dataset.look !== "cyber") throw Error("lost theme");
      get("footer button").click();
      await wait("operator restored", () => !get("footer button"));
      if (!(await stage("reclaimed"))) throw Error("controller still held");
      await stage("close");
      return;
    }
    await wait("device refused", () =>
      get(".empty")?.textContent.includes("Device disabled"),
    );
    get(".empty button:nth-child(2)").click();
    await stage("simulator requested");
    requestAnimationFrame(() => stage("first animation callback"));
    setTimeout(() => stage("timer fired " + get("#status")?.textContent), 500);
    await wait("Rust simulator", () =>
      get("#groups")?.innerText.includes("3.30 V"),
    );
    if (await stage("virtual input")) {
      const knob = get('[role="slider"][aria-label="CH1 volts per division"]');
      const box = knob.getBoundingClientRect();
      let pointer;
      knob.addEventListener(
        "pointerdown",
        (e) => {
          pointer = e.pointerId;
        },
        { once: true },
      );
      await stage(
        `drag ${Math.round(screenX + box.x + box.width / 2)} ${Math.round(screenY + box.y + box.height / 2)}`,
      );
      await wait(
        "primary drag",
        () => knob.getAttribute("aria-valuenow") === "3",
      );
      knob.dispatchEvent(
        new PointerEvent("pointercancel", {
          pointerId: pointer,
          bubbles: true,
        }),
      );
      if (knob.hasPointerCapture(pointer)) throw Error("capture retained");
      await stage("release mouse");
      await delay(300);
      if (knob.getAttribute("aria-valuenow") !== "3")
        throw Error("drag survived cancellation");
      get("#reset").click();
    }
    const measure = await stage("measure");
    if (measure) {
      await stage("full size");
      await wait("1440x900", () => innerWidth === 1440 && innerHeight === 900);
    }
    const disclosure = get("#info summary");
    disclosure.click();
    const instance = get("#instance"),
      identity = instance.textContent;
    const capture = () => get(".progress span:nth-child(2)").textContent;
    const initialCapture = capture();
    await wait("session progress", () => capture() !== initialCapture);
    await delay(1000);
    const bounds = instance.getBoundingClientRect();
    if (
      !/^Session \d+$/.test(identity) ||
      get("#instance") !== instance ||
      instance.textContent !== identity ||
      !bounds.width ||
      !bounds.height ||
      bounds.left < 0 ||
      bounds.right > innerWidth ||
      bounds.bottom > innerHeight ||
      !instance.contains(
        document.elementFromPoint(
          bounds.left + bounds.width / 2,
          bounds.top + bounds.height / 2,
        ),
      )
    )
      throw Error("unstable or obscured session identity");
    await stage(`stable ${identity}: ${initialCapture} to ${capture()}`);
    disclosure.click();
    const canvas = get("canvas"),
      ctx = canvas.getContext("2d"),
      stroke = ctx.stroke;
    let paints = 0,
      last = -1,
      bytes = 0,
      packets = 0,
      traceBytes = 0,
      traceArrays = 0,
      first,
      latest;
    const ids = new Set(),
      intervals = [];
    let prior;
    const decode = TextDecoder.prototype.decode;
    const FloatArray = window.Float32Array;
    window.Float32Array = new Proxy(FloatArray, {
      construct(target, args) {
        const array = Reflect.construct(target, args);
        traceArrays++;
        traceBytes += array.byteLength;
        return array;
      },
    });
    TextDecoder.prototype.decode = function (data, ...rest) {
      const text = decode.call(this, data, ...rest);
      if (data?.buffer && text.startsWith("{") && text.includes('"basis"')) {
        const id = JSON.parse(text).frame?.number;
        if (id) {
          first ??= id;
          latest = id;
          ids.add(id);
          const now = performance.now();
          if (prior !== undefined) intervals.push(now - prior);
          prior = now;
          bytes += data.buffer.byteLength;
          packets++;
        }
      }
      return text;
    };
    let input;
    let dispatched;
    function timestamp(event) {
      if (event.key === "m" || event.key === "c") {
        input = { key: event.key, start: performance.now() };
        dispatched = input;
        stage(`keydown ${event.key}`);
      }
    }
    function handled(event) {
      if (dispatched?.key !== event.key) return;
      const { start, key } = dispatched;
      dispatched = undefined;
      stage(`key handlers complete ${key} ms ${performance.now() - start}`);
      requestAnimationFrame(() =>
        stage(`animation callback ${key} ms ${performance.now() - start}`),
      );
    }
    window.addEventListener("keydown", timestamp, true);
    window.addEventListener("keydown", handled);
    ctx.stroke = function (...args) {
      if (input) {
        stage(
          `first stroke after ${input.key} ms ${performance.now() - input.start}`,
        );
        input = undefined;
      }
      const time = Math.floor(performance.now() / 16);
      if (time !== last) {
        paints++;
        last = time;
      }
      return stroke.apply(this, args);
    };
    const start = performance.now();
    await delay(measure ? 30000 : 3000);
    window.removeEventListener("keydown", timestamp, true);
    window.removeEventListener("keydown", handled);
    intervals.sort((a, b) => a - b);
    await stage(
      JSON.stringify({
        paints,
        visibility: document.visibilityState,
        ms: performance.now() - start,
        bytes,
        packets,
        unique: ids.size,
        packetIntervalP95: intervals[Math.floor(intervals.length * 0.95)],
        traceArrays,
        traceBytes,
        first,
        latest,
      }),
    );
    if (paints < 2 || !first || first === latest)
      throw Error("no live progress");
    window.Float32Array = FloatArray;
    const before = Number(latest);
    // Stall the renderer only. The native worker and session must keep moving.
    const until = performance.now() + 750;
    while (performance.now() < until) {}
    await wait("latest after stall", () => Number(latest) > before + 5);
    await stage(
      `recovered ${before} -> ${latest} after ${performance.now() - until} ms`,
    );
    const control = performance.now();
    get("#pause").click();
    await wait("paused", () => get("#status").innerText.includes("Paused"));
    await stage("pause visible ms " + (performance.now() - control));
    await stage("resize");
    await wait(
      "resized",
      () =>
        innerWidth === 760 &&
        canvas.width === Math.round(canvas.clientWidth * devicePixelRatio),
    );
    await stage("backing " + canvas.width + "x" + canvas.height);
    const dial = get('[role="slider"][aria-label="CH1 volts per division"]');
    const value = dial.getAttribute("aria-valuenow");
    dial.dispatchEvent(
      new PointerEvent("pointerdown", {
        button: 2,
        isPrimary: true,
        bubbles: true,
      }),
    );
    dial.dispatchEvent(
      new PointerEvent("pointermove", {
        clientY: -30,
        isPrimary: true,
        bubbles: true,
      }),
    );
    dial.dispatchEvent(new PointerEvent("pointercancel", { bubbles: true }));
    if (dial.getAttribute("aria-valuenow") !== value)
      throw Error("secondary drag");
    await stage("secondary pointer ignored");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "c" }));
    await wait("cursor shortcut", () => get("#cursor").ariaPressed === "true");
    get("#cursor").click();
    get("#record").click();
    await wait("writing", () => get("#status").innerText.includes("Recording"));
    await stage("cancel");
    await delay(200);
    if (
      !(await stage("cancelled")) ||
      !get("#status").innerText.includes("Recording")
    )
      throw Error("cancel failed");
    get("#gear").click();
    await wait("settings", () => get("#themes")?.children.length === 6);
    get("#looks [data-look=cyber]").click();
    await wait("Cyberpunk", () => document.body.dataset.look === "cyber");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await wait("return", () => get("#record"));
    get("#record").click();
    await wait("saved", () => get("#clips").textContent.includes("View"));
    get("#library").click();
    get("#clips button:nth-child(2)").click();
    await wait(
      "replay",
      () =>
        get("#status").innerText.includes("Recorded") &&
        get("#groups")?.innerText.includes("3.30 V"),
    );
    get("nav button:nth-child(2)").click();
    get("#cursor").click();
    await wait("spectrum", () => /[1-9].* kHz/.test(get("#delta")?.innerText));
    await stage(get("#delta").innerText);
    get(".transport button:last-child").click();
    await wait(
      "live restored",
      () =>
        get("#status").innerText.includes("Simulated") &&
        !get("#record").disabled,
    );
    get("#record").click();
    await wait("record before exit", () =>
      get("#status").innerText.includes("Recording"),
    );
    await stage("claim");
    await wait("peer before reload", () =>
      get("footer button")?.innerText.includes("Reclaim"),
    );
    if (await stage("virtual input")) {
      get("nav button").click();
      await stage("minimum size");
      await wait(
        "compact controls",
        () => innerWidth === 360 && innerHeight === 340 && get("#measurements"),
      );
      get("#info summary").click();
      await wait(
        "compact progress",
        () => get("#instance")?.getBoundingClientRect().width > 0,
      );
      await delay(500);
      const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
      if (
        !data.some((v) => v) ||
        canvas.clientHeight < 30 ||
        !get("#status").innerText.includes("Recording")
      )
        throw Error("empty compact plot or stopped recording");
      await stage(`compact recording ${canvas.width}x${canvas.height}`);
      await delay(1200);
      get("#measurements").click();
      await wait(
        "compact values",
        () =>
          get("#measurements").ariaExpanded === "true" && !canvas.clientHeight,
      );
      get("#measurements").click();
      await wait("compact return", () => canvas.clientHeight > 0);
      get("#info summary").click();
      await stage("resize");
      await wait("restore width", () => innerWidth === 760);
    }
    location.reload();
  } catch (e) {
    await stage(String(e) + " " + document.body.innerText.slice(0, 350));
    await stage("failed");
  }
})();
