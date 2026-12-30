(async () => {
  if (/*FRAME*/ false) {
    await document.fonts.ready;
    for (let i = 0; i < 3; ++i)
      await new Promise((resolve) => requestAnimationFrame(resolve));
  }
  const ids = (window.__isdsObservation ??= {
    document: crypto.getRandomValues(new Uint32Array(4)).join("-"),
    nodes: new WeakMap(),
    next: 0,
  });
  function identity(el) {
    if (!ids.nodes.has(el)) ids.nodes.set(el, ++ids.next);
    return ids.nodes.get(el);
  }
  const selector = "input,button,select,canvas,summary,[role=slider],output";
  if (!ids.listening) {
    ids.listening = true;
    ids.sequence = 0;
    ids.events = [];
    function record(e) {
      const el = e.target instanceof Element ? e.target.closest(selector) : null;
      if (e.type === "gotpointercapture") ids.pointer = e.pointerId;
      const rect = el?.getBoundingClientRect();
      ids.events.push({
        seq: ++ids.sequence,
        time: e.timeStamp,
        type: e.type,
        target: el && identity(el),
        pointer: e.pointerId,
        buttons: e.buttons,
        client: [e.clientX, e.clientY],
        local: rect && [e.clientX - rect.left, e.clientY - rect.top],
        captured: el?.hasPointerCapture(e.pointerId) ?? false,
      });
      if (ids.events.length > 32) ids.events.shift();
    }
    for (const type of [
      "pointerdown", "gotpointercapture", "pointermove", "pointerup",
      "lostpointercapture", "pointercancel",
    ]) window.addEventListener(type, record, { capture: true, passive: true });
    window.addEventListener("resize", record);
    window.addEventListener("blur", record);
  }
  const modal = document.querySelector("dialog[open]");
  const scope = modal ?? document;
  const nodes = [];
  const point = /*POINT*/ null;
  const actual =
    point &&
    document.elementFromPoint(
      point[0] / devicePixelRatio,
      point[1] / devicePixelRatio,
    );
  for (const el of scope.querySelectorAll(selector)) {
    const { x, y, width, height } = el.getBoundingClientRect();
    if (!width || !height || getComputedStyle(el).visibility !== "visible")
      continue;
    const hit = document.elementFromPoint(x + width / 2, y + height / 2);
    nodes.push({
      node: identity(el),
      id: el.id,
      role: el.getAttribute("role") ?? el.localName,
      name: (
        el.getAttribute("aria-label") ??
        el.labels?.[0]?.innerText ??
        el.innerText ??
        ""
      )
        .trim()
        .slice(0, 160),
      option: el.dataset.id ?? el.dataset.look,
      value: el.value ?? el.getAttribute("aria-valuenow"),
      pressed: el.getAttribute("aria-pressed"),
      checked:
        el.type === "checkbox" || el.type === "radio"
          ? el.checked
          : el.getAttribute("aria-checked"),
      disabled: el.matches(":disabled,[aria-disabled=true]"),
      focused: document.activeElement === el,
      captured: ids.pointer !== undefined && el.hasPointerCapture(ids.pointer),
      reachable: !!hit && el.contains(hit),
      bounds: [x, y, width, height],
    });
    if (nodes.length === 256) break;
  }
  const view = [
    document.querySelector("#lab")
      ? "settings"
      : document.querySelector("nav [aria-pressed=true]")?.innerText,
    modal ? identity(modal) : null,
    !!document.querySelector(".transport"),
    !!document.querySelector("#measureOptions"),
  ];
  window.__TAURI_INTERNALS__.invoke("observation", {
    snapshot: {
      document: ids.document,
      pointerTrace: ids.events,
      view,
      nodes,
      text: document.body.innerText.slice(0, 8192),
      delta: document.querySelector("#delta")?.innerText,
      focus: identity(document.activeElement),
      focusVisible: document.activeElement.matches(":focus-visible"),
      gearHovered: !!document.querySelector("#gear:hover"),
      canvasHovered: !!document.querySelector("canvas:hover"),
      bodyFocus: document.activeElement === document.body && !modal,
      hit: actual?.closest(selector)
        ? identity(actual.closest(selector))
        : null,
      width: innerWidth,
      height: innerHeight,
      scale: devicePixelRatio,
      style: document.body.dataset.look,
      palette: document.body.dataset.theme,
      fonts: document.fonts.status,
    },
  });
})();
