"""Deterministic event streams for the native drag handshake."""

import asyncio
import json
from unittest.mock import AsyncMock, patch
from ..native.drag import drag
from ..controller import Rejected
from ..mcp.runtime import Runtime
from .fixture import Local
from .scope import Scope


async def resize_readiness():
    """Stop at the first input and check which observation supplied its target."""
    from PIL import Image

    canvas = dict(
        id="",
        name="Two-channel oscilloscope",
        reachable=True,
        bounds=[10, 123, 1126, 736],
        ref="resize",
    )
    initial = dict(
        document="a",
        view=["Scope", None, False, False],
        width=1440,
        height=900,
        scale=1,
        fonts="loaded",
        nodes=[canvas],
    )
    for change in (
        {},
        dict(document="b"),
        dict(view=["Settings"]),
        dict(width=1400),
        dict(height=880),
        dict(scale=2),
        dict(fonts="loading"),
        dict(nodes=[dict(canvas, bounds=[11, 123, 1126, 736])]),
        dict(size=(1280, 800)),
    ):
        calls = []

        class Client:
            async def call(self, name, **args):
                calls.append((name, args.get("ref")))
                if name == "resize":
                    self.state = {"ui": initial}
                elif name == "screenshot":
                    self.image = Image.new("RGB", change.get("size", (1440, 900)))
                    ui = dict(initial, nodes=[dict(canvas, ref="frame")])
                    self.state = {"ui": {**ui, **change}}
                else:
                    raise StopAsyncIteration

        scope = Scope(Client())
        scope.simulator = AsyncMock()
        try:
            await scope.gestures()
        except StopAsyncIteration:
            assert not change, change
        except AssertionError:
            assert change
        expected = [("resize", None), ("screenshot", None)]
        if not change:
            expected.append(("pointer", "frame"))
        assert calls == expected, calls


def exercise(fault):
    events, releases = [], []
    node = dict(node=7, bounds=[0, 0, 100, 100], captured=False)
    ui = dict(
        document="a",
        pointerTrace=events,
        scale=1,
        nodes=[node],
        width=1440,
        height=900,
        view="scope",
        delta="held",
    )
    before = dict(ui)
    resizing = fault in ("resize", "continued")
    args = dict(action="resize_drag" if resizing else "drag", x=0, y=0, toX=0.8, toY=0)
    pos = [0, 0]

    def emit(kind, buttons=1):
        events.append(
            dict(
                type=kind,
                seq=len(events) + 1,
                target=7,
                pointer=1,
                client=pos.copy(),
                captured=node["captured"],
                buttons=buttons,
            )
        )

    def press():
        emit("pointerdown")
        node["captured"] = True
        emit("gotpointercapture")

    def move(x, y):
        pos[:] = [round(x * 100), 0]
        if pos[0] == 80:
            if fault == "missing":
                return pos
            if fault in ("pointercancel", "blur"):
                emit(fault)
            if fault == "continued":
                ui["delta"] = "changed"
        emit("pointermove")
        return pos

    def resize():
        ui.update(width=1400, height=880)
        emit("resize")
        node["captured"] = False
        emit("lostpointercapture")

    def release():
        releases.append(pos.copy())
        if fault != "no-up":
            emit("pointerup", 0)
        if node["captured"]:
            node["captured"] = False
            emit("lostpointercapture", 0)

    with patch("harness.native.drag.time") as clock:
        clock.monotonic.side_effect = (i / 20 for i in range(120))
        result = drag(
            before, node, args, move, press, release, resize, lambda: dict(ui=ui)
        )
    assert releases == [[80, 0]] and not node["captured"]
    assert ("dragUncertain" in result) == (fault not in ("normal", "resize"))
    return result


def controls():
    asyncio.run(resize_readiness())
    for case in (
        "normal",
        "resize",
        "continued",
        "pointercancel",
        "blur",
        "no-up",
        "missing",
    ):
        details = exercise(case)
    runtime = Runtime(factory=Local)
    state = runtime.invoke("start", {})
    try:
        with patch.object(runtime.connection, "call", return_value=details):
            try:
                runtime.invoke("pointer", state)
            except Rejected as exc:
                assert str(exc) == "DRAG_UNCERTAIN"
            else:
                raise AssertionError("Missing move accepted")
        last = sorted(runtime.evidence.path.glob("event-*.json"))[-1]
        assert json.loads(last.read_bytes())["result"] == details
    finally:
        runtime.close()
