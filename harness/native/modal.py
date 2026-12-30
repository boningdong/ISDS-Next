"""Zenity is a separate child without a transient parent in the locked rfd backend."""

import time
from ..container.preflight import require


def descendants(node):
    yield node
    for child in node:
        yield from descendants(child)


def answer(pid, title, warning, button):
    import pyatspi
    from PIL import ImageGrab
    import os

    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        windows = [
            w
            for app in pyatspi.Registry.getDesktop(0)
            if app.get_process_id() == pid
            for w in app
            if w.name == title
        ]
        if len(windows) == 1:
            nodes = [
                n
                for n in descendants(windows[0])
                if n.getState().contains(pyatspi.STATE_SHOWING)
            ]
            buttons = [n for n in nodes if n.getRole() == pyatspi.ROLE_PUSH_BUTTON]
            if warning in [n.name for n in nodes] and sorted(
                n.name.lower() for n in buttons
            ) == ["cancel", "ok"]:
                target = next(n for n in buttons if n.name.lower() == button.lower())
                require(
                    target.getState().contains(pyatspi.STATE_ENABLED),
                    "Disabled modal button",
                )
                image = ImageGrab.grab(xdisplay=os.environ["DISPLAY"])
                require(target.queryAction().doAction(0), "Modal action failed")
                return image
        time.sleep(0.05)
    raise RuntimeError("Ambiguous or missing confirmation")
