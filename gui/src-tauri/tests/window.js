(async () => {
  const events = [];
  const get = (selector) => document.querySelector(selector);
  const wait = async (name, match) => {
    const until = performance.now() + 8000;
    while (!match()) {
      if (performance.now() > until) throw Error(name + " timed out");
      await new Promise((done) => requestAnimationFrame(done));
    }
    events.push(name);
  };
  let passed = false;
  try {
    await wait("device refused", () =>
      get(".empty")?.textContent.includes("Device disabled"),
    );
    get(".empty button:nth-child(2)").click();
    await wait("Rust simulator", () =>
      get("#groups")?.innerText.includes("3.30 V"),
    );
    get("#pause").click();
    await wait("paused", () => get("#status").innerText.includes("Paused"));
    get("#record").click();
    await wait("writing", () => get("#status").innerText.includes("Recording"));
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
    events.push(
      get("canvas").width + "×" + get("canvas").height,
      get("#delta").innerText,
    );
    passed = true;
  } catch (e) {
    events.push(String(e), document.body.innerText.slice(0, 350));
  }
  await window.__TAURI_INTERNALS__.invoke("finish_test", {
    report: events.join("; "),
    passed,
  });
})();
