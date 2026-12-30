"""In-memory protocol double. Only this test module can start it."""

import asyncio
import time
from ..controller import Controller
from ..mcp.runtime import Runtime
from ..mcp.server import Server


class Fixture:
    def __init__(self):
        self.pid = 0
        self.window = 1
        self.document = 1
        self.focus = 1
        self.disabled = False
        self.covered = False
        self.width = 800
        self.picker = None
        self.pressed = False
        self.recording = False
        self.control = 1
        self.count = 0
        self.delay = 0

    def launch(self, replay):
        self.pid += 1
        return self.observe()

    def observe(self, point=None):
        control = dict(
            node=self.control,
            name="Grid",
            id="grid",
            disabled=self.disabled,
            focused=True,
            reachable=True,
            pressed=self.pressed,
            bounds=[12, 18, 24, 12],
        )
        return dict(
            window=self.window,
            process=self.pid,
            origin=[0, 0],
            session=dict(generation=1, recording=self.recording),
            ui=dict(
                nodes=[control],
                document=self.document,
                view="scope",
                focus=self.focus,
                hit=self.control if not self.covered else None,
                width=self.width,
                height=480,
                scale=1,
            ),
        )

    def clear(self):
        self.picker = None

    def execute(self, name, args, state, node):
        time.sleep(self.delay)
        self.count += 1
        if name == "pointer":
            self.pressed = not self.pressed
            self.recording = self.pressed
        if name == "resize":
            self.width = args["width"]
        if name == "prepare_dialog":
            self.picker = args["selection"]
        if name == "screenshot":
            return {
                "png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            }
        return {}

    def stop(self):
        return {"exit": 0, "retired": True, "closedRecording": self.recording}


class Local(Controller):
    def __init__(self, evidence, recovery):
        super().__init__(Fixture())
        self.app.delay = 0.03

    def open(self):
        pass

    def close(self):
        pass


if __name__ == "__main__":
    import sys

    class Delayed(Local):
        def open(self):
            time.sleep(0.3)

    asyncio.run(
        Server(Runtime(factory=Delayed if "--delay" in sys.argv else Local)).serve()
    )
