# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.26.0", "pyte==0.8.2"]
# ///
"""Exercise the official MCP client alongside the real keyboard-driven scope."""

import asyncio
import contextlib
import os
import pty
import select
import subprocess
import sys
import tempfile
import termios
import threading
import time
from pathlib import Path

import pyte
from reference import basis, call, change, cli, sdk


class Terminal:
    def __init__(self, binary, home):
        self.master, self.slave = pty.openpty()
        termios.tcsetwinsize(self.slave, (30, 120))
        self.initial = termios.tcgetattr(self.slave)
        self.proc = subprocess.Popen(
            [binary, "scope", "--simulate"],
            stdin=self.slave,
            stdout=self.slave,
            stderr=subprocess.PIPE,
            start_new_session=True,
            env={"HOME": home, "TERM": "xterm-256color"},
            cwd=home,
        )
        self.screen = pyte.Screen(120, 30)
        self.stream = pyte.ByteStream(self.screen)
        self.lock = threading.Lock()
        self.reader = threading.Thread(target=self.drain)
        self.reader.start()
        print("scope --simulate 120x30", self.proc.pid)

    def drain(self):
        while True:
            if select.select([self.master], [], [], 0.05)[0]:
                with self.lock:
                    self.stream.feed(os.read(self.master, 65536))
            elif self.proc.poll() is not None:
                return

    def wait(self, marker):
        deadline = time.monotonic() + 5
        while True:
            with self.lock:
                lines = self.screen.display
            for line in lines:
                if marker in line:
                    print("screen", line.strip())
                    return line
            assert self.proc.poll() is None and time.monotonic() < deadline, (
                marker,
                lines,
            )
            time.sleep(0.02)

    def press(self, key):
        print("key", repr(key))
        os.write(self.master, key)

    def exited(self, code=0):
        status = self.proc.wait(timeout=5)
        self.reader.join(timeout=2)
        err = self.proc.stderr.read()
        print("scope exit", status, err)
        # macOS clears transient PENDIN on the next readiness check.
        select.select([self.slave], [], [], 0)
        assert status == code and termios.tcgetattr(self.slave) == self.initial
        return err

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=5)
        self.reader.join(timeout=2)
        os.close(self.master)
        os.close(self.slave)


async def operator_change(binary, home, flag, value):
    state = cli(binary, home, "configure", flag, value)
    async with asyncio.timeout(3):
        while cli(binary, home, "inspect")["latest_revision"] != state["revision"]:
            await asyncio.sleep(0.02)
    return state


async def grants(binary, home, tui, a, b):
    first = await call(a, "status")
    await call(a, "configure", change(first), "control_denied")
    grant = await call(a, "claim", basis(first))
    assert grant["controller"] == grant["peer"]
    tui.wait("AI #" + grant["peer"])
    state = await call(a, "configure", change(grant, 4000000, 16000))
    tui.wait("Accepted 4 MSa/s")
    # Acceptance can precede the first displayed frame at the new rate.
    tui.wait("4000000 Hz ×16000")
    tui.wait("4 MSa/s lock")
    await call(a, "configure", change(grant), "stale_revision")
    for name in ("claim", "release", "configure"):
        await call(
            b,
            name,
            change(state) if name == "configure" else basis(state),
            "control_denied",
        )
    cli(binary, home, "configure", "--rate", "1000000", error="control_denied")
    tui.press(b"f")
    tui.press(b"R")
    tui.wait("Stop")
    other = await call(b, "status")
    assert other["revision"] == state["revision"] and other["peer"] != grant["peer"]
    args = {"capture_id": other["capture_id"], "channel": 1}
    one, two = await asyncio.gather(*(call(c, "measure", args) for c in (a, b)))
    assert one == two
    inspect = cli(binary, home, "inspect")
    assert (
        inspect["revision"] == state["revision"]
        and inspect["controller"] == grant["peer"]
    )
    tui.press(b"\x07")
    tui.wait("Operator")
    await call(a, "configure", change(state), "stale_control")
    assert cli(binary, home, "inspect")["controller"] == "0"
    operator = await operator_change(binary, home, "--rate", "1000000")
    tui.wait("Accepted 1 MSa/s")
    tui.press(b"R")
    async with asyncio.timeout(5):
        while not list(Path(home).glob("capture-*.isds")):
            await asyncio.sleep(0.03)
    saved = list(Path(home).glob("capture-*.isds"))
    print("saved", saved)
    assert len(saved) == 1
    new = await call(a, "claim", basis(operator))
    await call(a, "configure", change(state), "stale_control")
    released = await call(a, "release", basis(new))
    assert released["controller"] == "0"
    await call(a, "configure", change(new), "stale_control")
    operator = await operator_change(binary, home, "--samples", "16000")
    grant = await call(a, "claim", basis(operator))
    start = time.monotonic()
    active = await call(a, "configure", change(grant))
    configured = time.monotonic()
    for delay in (10, 20, 29, 30.2):
        await asyncio.sleep(max(0, configured + delay - time.monotonic()))
        snap = await call(a, "status")
        print(
            "seconds since controller configure",
            time.monotonic() - configured,
            "start",
            start,
        )
        if delay < 30:
            assert snap["controller"] == active["peer"]
            await call(a, "claim", basis(snap), "control_denied")
            rejected = await call(
                a, "configure", change(snap, 123), "unsupported_settings"
            )
            message = rejected["error"]["message"]
            assert "capabilities" in message and "session" in message, message
            assert "identify" not in message and "--device" not in message
    assert snap["controller"] == "0"
    await call(a, "configure", change(active), "stale_control")
    operator = await operator_change(binary, home, "--samples", "16000")
    last = await call(a, "claim", basis(operator))
    tui.wait("AI #" + last["peer"])


async def run(binary):
    with (
        tempfile.TemporaryDirectory(
            dir="/private/tmp" if sys.platform == "darwin" else None
        ) as home,
        contextlib.closing(Terminal(binary, home)) as tui,
    ):
        tui.wait("Owner")
        async with asyncio.timeout(65), sdk(binary, home) as b:
            async with sdk(binary, home) as a:
                await grants(binary, home, tui, a, b)
            tui.wait("Operator")
            assert (await call(b, "status"))["controller"] == "0"
            cli(binary, home, "configure", "--samples", "16000")
        tui.press(b"q")
        tui.wait("End shared session?")
        tui.press(b"Y")
        tui.exited()


if __name__ == "__main__":
    asyncio.run(run(Path(sys.argv[1]).resolve()))
