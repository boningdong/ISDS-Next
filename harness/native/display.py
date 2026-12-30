"""X11 operations are confined to the authenticated private display."""

import os
import time
from .modal import answer
from ..container.preflight import require


def point(node, x, y, scale):
    left, top, width, height = node["bounds"]
    require(0 <= x < 1 and 0 <= y < 1 and scale > 0, "Invalid target")
    return int((left + width * x) * scale), int((top + height * y) * scale)


class Display:
    def __init__(self):
        from Xlib.display import Display
        from Xlib import X

        self.x = X
        self.connection = Display()
        self.root = self.connection.screen().root
        require(self.connection.has_extension("XTEST"), "Missing XTEST")

    def window(self, pid, title):
        from Xlib import Xatom

        atom = self.connection.intern_atom("_NET_WM_PID")
        candidates = []
        for win in self.root.query_tree().children:
            if win.get_attributes().map_state != self.x.IsViewable:
                continue
            prop = win.get_full_property(atom, Xatom.CARDINAL)
            if prop and prop.value[0] == pid and win.get_wm_name() == title:
                candidates.append(win)
        require(len(candidates) == 1, "Ambiguous window")
        return candidates[0]

    def focus(self, win):
        win.set_input_focus(self.x.RevertToParent, self.x.CurrentTime)
        self.connection.sync()

    def check(self, win):
        require(self.connection.get_input_focus().focus == win, "Focus changed")
        geo = win.get_geometry()
        require(
            geo.x >= 0
            and geo.y >= 0
            and geo.x + geo.width <= 1600
            and geo.y + geo.height <= 1000,
            "Window clipped",
        )
        return geo

    def capture(self, win):
        from PIL import ImageGrab

        geo = self.check(win)
        windows = self.root.query_tree().children
        for other in windows[windows.index(win) + 1 :]:
            attrs = other.get_attributes()
            if (
                attrs.map_state != self.x.IsViewable
                or attrs.win_class == self.x.InputOnly
            ):
                continue
            rect = other.get_geometry()
            require(
                rect.x + rect.width <= geo.x
                or rect.y + rect.height <= geo.y
                or rect.x >= geo.x + geo.width
                or rect.y >= geo.y + geo.height,
                "Covered framebuffer",
            )
        image = ImageGrab.grab(xdisplay=os.environ["DISPLAY"])
        require(image.size == (1600, 1000), "Invalid framebuffer")
        return image.crop((geo.x, geo.y, geo.x + geo.width, geo.y + geo.height))

    def action(self, win, ui, node, args, observe):
        from Xlib import XK
        from Xlib.ext.xtest import fake_input

        geo = self.check(win)
        details = {}
        con, x = self.connection, self.x
        if "width" in args:
            win.configure(width=args["width"], height=args["height"], x=0, y=0)
        elif "key" in args:
            code = con.keysym_to_keycode(XK.string_to_keysym(args["key"]))
            require(code > 0, "Unsupported key")
            fake_input(con, x.KeyPress, code)
            fake_input(con, x.KeyRelease, code)
        else:

            def move(a, b):
                px, py = point(node, a, b, ui["scale"])
                require(
                    0 <= px < geo.width and 0 <= py < geo.height, "Outside viewport"
                )
                fake_input(con, x.MotionNotify, x=geo.x + px, y=geo.y + py)
                con.sync()

            a, b = args.get("x", 0.5), args.get("y", 0.5)
            move(a, b)
            require(self.root.query_pointer().child == win, "Covered target")
            if args["action"] != "hover":
                button = {"up": 4, "down": 5}.get(args["action"], 1)
                fake_input(con, x.ButtonPress, button)
                try:
                    if args["action"] in ("drag", "resize_drag"):
                        for i in range(1, 11):
                            move(
                                a + (args["toX"] - a) * i / 10,
                                b + (args["toY"] - b) * i / 10,
                            )
                            time.sleep(0.015)
                            if args["action"] == "resize_drag" and i == 5:
                                time.sleep(0.1)
                                mid = observe()["ui"]
                                require(
                                    any(
                                        n["node"] == node["node"] and n["captured"]
                                        for n in mid["nodes"]
                                    ),
                                    "Drag never captured",
                                )
                                details["heldDelta"] = mid.get("delta")
                                win.configure(width=1400, height=880)
                                con.sync()
                                time.sleep(0.2)
                                geo = self.check(win)
                                after = observe()["ui"]
                                require(
                                    after["document"] == ui["document"]
                                    and (after["width"], after["height"]) == (1400, 880)
                                    and not any(n["captured"] for n in after["nodes"]),
                                    "Resize did not cancel drag",
                                )
                finally:
                    fake_input(con, x.ButtonRelease, button)
                    con.sync()
        con.sync()
        return details

    def close(self, win, process, hosted, cancel=False):
        from Xlib.protocol.event import ClientMessage
        from pathlib import Path

        atom = self.connection.intern_atom
        self.check(win)
        win.send_event(
            ClientMessage(
                window=win,
                client_type=atom("WM_PROTOCOLS"),
                data=(32, [atom("WM_DELETE_WINDOW"), self.x.CurrentTime, 0, 0, 0]),
            )
        )
        self.connection.sync()
        if not hosted:
            return None
        until = time.monotonic() + 4
        while time.monotonic() < until:
            helpers = []
            for task in Path(f"/proc/{process.pid}/task").glob("*/children"):
                try:
                    for child in task.read_text().split():
                        if os.readlink(f"/proc/{child}/exe") == "/usr/bin/zenity":
                            helpers.append(int(child))
                except OSError:
                    continue
            if len(helpers) == 1:
                title = "End this session?"
                # A newly spawned helper may not have mapped its X window yet.
                try:
                    self.window(helpers[0], title)
                except RuntimeError:
                    time.sleep(0.05)
                    continue
                return answer(
                    helpers[0],
                    title,
                    "Closing ends a hosted session for all clients and stops your recording.",
                    "Cancel" if cancel else "Ok",
                )
            time.sleep(0.05)
        raise RuntimeError("Unverified confirmation helper")
