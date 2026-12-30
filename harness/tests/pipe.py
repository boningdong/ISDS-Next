"""Raw stdio client with explicit reads so tests can interrupt transport at a known stage."""

import json
import os
import select
import subprocess
import time
from contextlib import contextmanager
from .client import launch
from ..evidence import output


class Pipe:
    def __init__(self, p):
        self.p = p
        self.buffer = bytearray()
        self.seq = 0
        self.state = {}

    def send(self, method, params, notify=False):
        packet = dict(jsonrpc="2.0", method=method, params=params)
        if not notify:
            self.seq += 1
            packet["id"] = self.seq
        self.p.stdin.write(json.dumps(packet).encode() + b"\n")
        self.p.stdin.flush()
        return self.seq

    def receive(self, seq, timeout=10):
        end = time.monotonic() + timeout
        while b"\n" not in self.buffer:
            assert select.select(
                [self.p.stdout], [], [], max(0, end - time.monotonic())
            )[0], "reply timeout"
            chunk = os.read(self.p.stdout.fileno(), 65536)
            assert chunk and len(self.buffer) <= 16 << 20
            self.buffer.extend(chunk)
        line, _, self.buffer = self.buffer.partition(b"\n")
        result = json.loads(line)
        assert result["id"] == seq
        return result["result"]

    def tool(self, name, wait=True, **args):
        if name not in ("start", "status"):
            for key in ("runId", "generation", "snapshot"):
                if key != "snapshot" or name not in ("snapshot", "stop", "restart"):
                    args[key] = self.state[key]
        seq = self.send("tools/call", dict(name="desktop_" + name, arguments=args))
        if not wait:
            return seq
        result = self.receive(
            seq, 60 if name == "start" else 30 if name == "stop" else 10
        )
        data = result["structuredContent"]
        assert not result["isError"], data.get("error")
        if "ui" in data:
            self.state = data
        return data

    def click(self, name):
        (node,) = [
            n
            for n in self.state["ui"]["nodes"]
            if name in (n["name"], n["id"]) and n["reachable"]
        ]
        self.tool("pointer", ref=node["ref"], action="click")

    def until(self, condition):
        end = time.monotonic() + 6
        while not condition(self.state):
            assert time.monotonic() < end
            time.sleep(0.1)
            self.tool("snapshot")


@contextmanager
def connected(native, delay=False, simulator=False):
    import sys

    cmd = (
        [sys.executable, "-B", "-m", "harness.tests.simulator"]
        if simulator and not native
        else launch(native)
    )
    if delay and not native:
        cmd.append("--delay")
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        try:
            c = Pipe(p)
            c.receive(
                c.send(
                    "initialize",
                    dict(clientInfo={}, protocolVersion="2025-06-18", capabilities={}),
                )
            )
            c.send("notifications/initialized", {}, True)
            yield c
        finally:
            if not p.stdin.closed:
                p.stdin.close()
            if p.poll() is None:
                p.wait(timeout=35)


def interruptions(native):
    for starting in (True, False):
        for action in ("cancel", "signal", "eof"):
            with connected(native, starting) as c:
                if starting:
                    seq = c.tool("start", wait=False)
                    end = time.monotonic() + 5
                    while True:
                        status = c.tool("status")
                        if status["stage"] in ("preflight", "starting"):
                            break
                        assert time.monotonic() < end
                        time.sleep(0.01)
                else:
                    c.tool("start")
                    if native:
                        c.click("Simulator")
                        c.until(lambda s: s["session"]["owner"])
                    c.click("record" if native else "Grid")
                    c.until(lambda s: s["session"]["recording"])
                    status = c.state
                    seq = c.tool("screenshot", wait=False)
                run = output() / status["runId"]
                if action == "cancel":
                    c.send("notifications/cancelled", dict(requestId=seq), True)
                if action == "signal":
                    c.p.terminate()
                else:
                    c.p.stdin.close()
                # Drain until EOF here; blocked output is a separate load case.
                end = time.monotonic() + 30
                size = 0
                while True:
                    assert select.select(
                        [c.p.stdout], [], [], max(0, end - time.monotonic())
                    )[0]
                    chunk = os.read(c.p.stdout.fileno(), 65536)
                    if not chunk:
                        break
                    size += len(chunk)
                assert c.p.wait(timeout=2) == 0
                if action == "cancel":
                    assert not size and not c.buffer
                result = json.loads((run / "manifest.json").read_text())["result"]
                assert (
                    result["stage"] == "stopped"
                    and result["exit"] == 0
                    and result["retired"]
                )
                if native:
                    assert not json.loads((run / "cleanup.json").read_text())["forced"]
                else:
                    assert result["closedRecording"] != starting
                print("starting" if starting else "recording", action, run.name)
