"""Test-only MCP transport fixture backed by the offline Rust example, without a window."""

import asyncio
import json
from pathlib import Path
import select
import subprocess
from .fixture import Fixture, Local, Server, Runtime
from .portable import fixture, prepare


class Simulator(Fixture):
    def exchange(self, cmd, **args):
        self.child.stdin.write(json.dumps(dict(cmd=cmd, **args)).encode() + b"\n")
        self.child.stdin.flush()
        assert select.select([self.child.stdout], [], [], 4)[0]
        return json.loads(self.child.stdout.readline())["Ok"]

    def launch(self, replay):
        self.temp = fixture()
        home = Path(self.temp.name)
        env = prepare(home)
        self.child = subprocess.Popen(
            [Path(env["CARGO_TARGET_DIR"]) / "debug/examples/offline"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            cwd=home,
            env=env,
        )
        self.pid = self.child.pid
        self.exchange("bootstrap")
        self.session = self.exchange("connect", simulator=True)
        assert self.session["owner"] and self.session["source"] == "Simulated"
        return self.observe()

    def observe(self, point=None):
        view = dict(
            width=1440,
            time_us=200,
            pan=0,
            level=0.5,
            source=1,
            falling=False,
            mode=0,
            spectrum=False,
        )
        raw = bytes(self.exchange("poll", view=view))
        header = json.loads(raw[4 : 4 + int.from_bytes(raw[:4], "little")])
        assert (
            header["owner"] and header["rate"] == 1000000 and header["length"] == 16000
        )
        frame = header["frame"]
        if frame:
            assert len(frame["values"]) == 2
        state = super().observe(point)
        state["session"] = self.session
        state["ui"].update(
            text=f"Capture #{frame['number'] if frame else 0} Received {header['received']}",
            width=1440,
            height=900,
        )
        return state

    def stop(self):
        try:
            last = self.observe()["ui"]["text"]
        finally:
            self.child.stdin.close()
            assert self.child.wait(timeout=10) == 0
            self.temp.cleanup()
        return dict(exit=0, retired=True, lastText=last)


class Offline(Local):
    def __init__(self, evidence, recovery):
        super().__init__(evidence, recovery)
        self.app = Simulator()


if __name__ == "__main__":
    runtime = Runtime(factory=Offline)
    runtime.source = "offline-rust-fixture"
    asyncio.run(Server(runtime).serve())
