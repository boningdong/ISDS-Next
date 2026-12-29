// An instrument drag is relative to the layout where it began. Stop it even
// when a keyboard disclosure changes the layout without moving the pointer.
export function captureDrag(element: HTMLElement, id: number) {
  element.setPointerCapture(id);
  const listeners = new AbortController();
  const { signal } = listeners;
  function release() {
    listeners.abort();
    if (element.hasPointerCapture(id)) element.releasePointerCapture(id);
  }
  function finish(event: PointerEvent) {
    if (event.pointerId === id) release();
  }
  window.addEventListener("resize", release, { signal });
  window.addEventListener("blur", release, { signal });
  window.addEventListener("pointerup", finish, { signal, capture: true });
  window.addEventListener("pointercancel", finish, { signal, capture: true });
  element.addEventListener("lostpointercapture", finish, { signal });
  document.addEventListener(
    "toggle",
    (event) => {
      if (event.target instanceof Element && event.target.matches("#info"))
        release();
    },
    { signal, capture: true },
  );
}
