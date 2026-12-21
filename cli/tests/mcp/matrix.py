# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.26.0", "pyte==0.8.2", "psutil==7.2.2"]
# ///
"""Check real simulator ownership and frame identity across desktop clients."""

import asyncio
import contextlib
import fcntl
import hashlib
import itertools
import json
import os
import re
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import psutil
from control import Terminal
from reference import basis, call, change, cli, sdk


def event(*fields):
    print(f"{time.monotonic():.3f}", *fields, flush=True)


def owner_of(binary, home, state, terminal, recorder):
    runtime = home / ".isds"
    session = int(state["session"])
    record = runtime / "simulator"
    socket = runtime / f"s{session:016x}"
    assert json.loads(record.read_text())["instance"] == session
    for path, mode in [(runtime, 0o700), (record, 0o600), (socket, 0o600)]:
        info = path.stat()
        assert info.st_uid == os.geteuid() and info.st_mode & 0o777 == mode
        event(path.name, oct(mode))
    lock = runtime / "simulator.lock"
    with lock.open() as handle:
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            pass
        else:
            raise AssertionError("unreserved simulator")
    roles = {terminal.proc.pid: "scope", recorder.pid: "record"}
    holders = []
    listeners = []
    for child in psutil.Process().children(recursive=True):
        if child.exe() != str(binary):
            continue
        roles.setdefault(child.pid, "mcp")
        assert not child.net_connections(kind="inet")
        if any(f.path == str(lock) for f in child.open_files()):
            holders.append(child.pid)
        if any(c.laddr == str(socket) for c in child.net_connections(kind="unix")):
            listeners.append(child.pid)
    event("clients", roles, "lock", holders, "socket", listeners, "no IP sockets")
    assert sorted(roles.values()) == ["mcp", "record", "scope"]
    assert len(holders) == 1 and holders == listeners
    owner = roles[holders[0]]
    assert state["owner"] == (owner == "mcp")
    terminal.wait("Owner" if owner == "scope" else "Attached")
    return owner


async def staged(home, recorder, target=None):
    # Only this test's single writer uses the private directory. A partial
    # append is provisional; require the complete v1 record including CRC.
    async with asyncio.timeout(5):
        while not (paths := list(home.glob("*.partial"))):
            assert recorder.poll() is None
            await asyncio.sleep(0.01)
        (path,) = paths
        with path.open("rb") as stream:

            async def read(size):
                data = bytearray()
                while len(data) < size:
                    block = stream.read(size - len(data))
                    if not block:
                        assert recorder.poll() is None
                        await asyncio.sleep(0.01)
                    data.extend(block)
                return data

            assert await read(10) == b"ISDSREC\n\x01\x00"
            for ordinal in itertools.count(1):
                header = await read(5)
                kind, size = struct.unpack("<BI", header)
                assert kind == 1 and size <= 16 << 20
                body = await read(size)
                assert struct.unpack("<I", await read(4))[0] == zlib.crc32(
                    header + body
                )
                origin, session, number = struct.unpack_from("<BQQ", body)
                assert origin == 0
                if target is None or number >= int(target["number"]):
                    if target:
                        assert (str(session), str(number)) == (
                            target["session"],
                            target["number"],
                        )
                    event("staged", session, number, "ordinal", ordinal)
                    return ordinal


def shown(terminal):
    line = terminal.wait("Shown simulated:")
    key = re.search(r"simulated:\d+:\d+", line)[0]
    return key, dict(zip(("origin", "session", "number"), key.split(":")))


async def compare(binary, client, terminal, home):
    state = await call(client, "status")
    grant = await call(client, "claim", basis(state))
    terminal.wait("AI #" + grant["peer"])
    error = await call(client, "configure", change(grant, 123), "unsupported_settings")
    message = error["error"]["message"]
    assert "capabilities" in message and "session" in message
    assert "identify" not in message and "--device" not in message
    assert await call(client, "capabilities") == grant["capabilities"]
    current = await call(client, "status")
    for field in ("accepted", "revision", "epoch", "controller"):
        assert current[field] == grant[field]
    configured = await call(client, "configure", change(grant))
    terminal.wait("1000000 Hz ×1600 ")
    terminal.press(b" ")
    terminal.wait("Frozen")
    key, identity = shown(terminal)
    results = []
    for channel in (None, 1, 2):
        tool = "capture" if channel is None else "measure"
        args = {} if channel is None else {"channel": channel}
        flags = [] if channel is None else ["--channel", str(channel)]
        data = await call(client, tool, dict(args, capture_id=identity))
        assert data == cli(binary, home, tool, "--capture-id", key, *flags)
        assert data["capture_id"] == identity
        assert data["revision"] == configured["revision"]
        assert data["requested"] == data["applied"] == configured["accepted"]
        event(
            tool,
            channel,
            identity,
            data.get("measurement"),
            hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest(),
        )
        results.append(data)
    with terminal.lock:
        screen = "\n".join(terminal.screen.display)
    event("frozen", screen)
    for data in results[1:]:
        measurement = data["measurement"]
        stats, pulse = measurement["statistics"], measurement["pulse"]
        for label in (
            f"{stats['peak_to_peak']:.2f} V",
            f"{stats['mean']:.2f} V",
            f"{pulse['frequency_hz'] / 1000:.2f} kHz",
            f"{pulse['duty']:.1%}",
        ):
            assert label in screen, label
    terminal.press(b"?")
    terminal.wait("Scope keys")
    terminal.press(b"\x07")
    async with asyncio.timeout(3):
        while cli(binary, home, "inspect")["controller"] != "0":
            await asyncio.sleep(0.02)
    await call(client, "configure", change(configured), "stale_control")
    cli(binary, home, "configure", "--samples", "3200")
    terminal.press(b"\x1b")
    terminal.wait("Operator")
    return results


def replay(binary, home, ordinal, expected, session):
    for i, live in enumerate(expected):
        flags = ["--measure", "--channel", str(i)] if i else []
        output = subprocess.run(
            [
                binary,
                "replay",
                "--input",
                "clip.isds",
                "--frame",
                str(ordinal),
                "--json",
                *flags,
            ],
            cwd=home,
            env={"HOME": str(home)},
            capture_output=True,
            check=True,
            timeout=8,
        )
        frame = json.loads(output.stdout)["result"]
        assert not output.stderr and int(frame["frame"]) == ordinal
        event("replay", ordinal, frame["capture_id"], frame["frames"], flags)
        if live:
            assert {k: frame[k] for k in live if k != "revision"} == {
                k: v for k, v in live.items() if k != "revision"
            }
        assert frame["capture_id"]["session"] == session


def stop(recorder):
    if recorder.poll() is None:
        recorder.kill()
        recorder.wait(timeout=5)


async def run(binary, order, home, stack):
    race = order is None
    barrier = threading.Barrier(3, timeout=5) if race else None
    event("launch", order or "race")

    def launch(role):
        if barrier:
            barrier.wait()
        event("start", role)
        if role == "scope":
            tui = Terminal(binary, str(home))
            stack.callback(tui.close)
            return tui
        proc = subprocess.Popen(
            [binary, "record", "--simulate", "--json", "--output", "clip.isds"],
            cwd=home,
            env={"HOME": str(home)},
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        stack.callback(stop, proc)
        return proc

    async with contextlib.AsyncExitStack() as connections:
        if race:
            # Join both launches before cleanup even if SDK initialization fails.
            with ThreadPoolExecutor(max_workers=2) as pool:
                scope = pool.submit(launch, "scope")
                recording = pool.submit(launch, "record")
                barrier.wait()
                event("start mcp")
                client = await connections.enter_async_context(sdk(binary, str(home)))
                tui, rec = scope.result(), recording.result()
        else:
            for role in order:
                if role == "scope":
                    tui = launch(role)
                    tui.wait("Shown simulated:")
                elif role == "record":
                    rec = launch(role)
                    await staged(home, rec)
                else:
                    event("start mcp")
                    client = await connections.enter_async_context(
                        sdk(binary, str(home))
                    )
                    await call(client, "status")
                event("ready", role)
        await staged(home, rec)
        key, identity = shown(tui)
        frame = cli(binary, home, "capture", "--capture-id", key)
        state = await call(client, "status")
        owner = owner_of(binary, home, state, tui, rec)
        assert race or order[0] == owner
        assert (
            frame["capture_id"] == identity and identity["session"] == state["session"]
        )
        assert frame["requested"] == state["accepted"] and state["revision"] == "1"
        assert cli(binary, home, "inspect")["session"] == state["session"]
        expected = [None]
        ordinal = 1
        if order == ("scope", "record", "mcp"):
            expected = await compare(binary, client, tui, home)
            ordinal = await staged(home, rec, expected[0]["capture_id"])
        rec.send_signal(signal.SIGINT)
        out, err = rec.communicate(timeout=6)
        event("record", rec.returncode, out, err)
        assert rec.returncode == 0 and not err
        replay(binary, home, ordinal, expected, state["session"])
        if owner == "scope":
            tui.press(b"q")
            tui.wait("End shared session?")
            tui.press(b"Y")
            tui.exited()
        elif owner == "record":
            assert b"session_" in tui.exited(1)
    if owner == "mcp":
        assert b"session_" in tui.exited(1)
    assert [p.name for p in (home / ".isds").iterdir()] == ["simulator.lock"]
    event("PASS", order or "race", owner)


async def main(binary):
    if not __debug__:
        raise RuntimeError("Run with Python assertions enabled")
    for order in [
        *itertools.permutations(("scope", "record", "mcp")),
        None,
        None,
        None,
    ]:
        with (
            tempfile.TemporaryDirectory(
                dir="/private/tmp" if sys.platform == "darwin" else None
            ) as root,
            contextlib.ExitStack() as stack,
        ):
            async with asyncio.timeout(30):
                await run(binary, order, Path(root), stack)


if __name__ == "__main__":
    asyncio.run(main(Path(sys.argv[1]).resolve(strict=True)))
