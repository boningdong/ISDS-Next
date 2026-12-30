"""Boundary failures which must remain testable even on a host without Docker."""

import json
import subprocess
from .client import launch
from .fixture import Local
from .visual import negative
from ..evidence import Evidence
from ..mcp.runtime import Runtime, image_bytes
from ..container.connection import inspect_policy
from ..container.build import OWNER_KEY, owner


def rejects(fn, *args):
    try:
        fn(*args)
    except (RuntimeError, OSError, ValueError):
        return
    raise AssertionError("Unsafe operation accepted")


def test():
    negative()
    evidence = Evidence("fault")
    for name in ("../escape.png", "/absolute.log", ".hidden.json", "file.isds"):
        rejects(evidence.save, name, b"")
    evidence.save("keep.log", b"keep")
    rejects(evidence.save, "keep.log", b"overwrite")
    (evidence.path / "linked.log").symlink_to("keep.log")
    rejects(evidence.save, "linked.log", b"overwrite")
    assert (evidence.path / "keep.log").read_bytes() == b"keep"
    rejects(image_bytes, "AAAA")
    info = dict(
        Image="image",
        Mounts=[],
        Config=dict(User="10001:10001", Labels={"isds.run": "run", OWNER_KEY: owner()}),
        HostConfig=dict(
            NetworkMode="none",
            Privileged=False,
            IpcMode="private",
            CapDrop=["ALL"],
            SecurityOpt=["no-new-privileges"],
        ),
    )
    inspect_policy(info, "image", "run")
    for k, v in dict(
        Devices=["usb"],
        NetworkMode="bridge",
        Privileged=True,
        SecurityOpt=["seccomp=unconfined"],
        CapAdd=["ALL"],
        IpcMode="host",
    ).items():
        rejects(
            inspect_policy,
            dict(info, HostConfig={**info["HostConfig"], k: v}),
            "image",
            "run",
        )
    for point in ("open", "launch", "stop", "close"):
        events = []

        class Broken(Local):
            def open(self):
                events.append("open")
                if point == "open":
                    raise RuntimeError("No display")

            def call(self, name, args):
                events.append(name)
                if (name, point) in (("start", "launch"), ("stop", "stop")):
                    raise TimeoutError("timed out")
                return super().call(name, args)

            def close(self):
                events.append("close")
                if point == "close":
                    raise RuntimeError("controller failed")

        runtime = Runtime(factory=Broken)
        if point in ("open", "launch"):
            rejects(runtime.invoke, "start", {})
            runtime.failure = "START_FAILED"
            runtime.close()
        else:
            runtime.invoke("start", {})
            rejects(runtime.close)
        assert runtime.stage == "failed" and events[-1] == "close"
        evidence.report(point, events)
    # A real unread stdout pipe must terminate, even while the client keeps stdin open.
    p = subprocess.Popen(
        launch(False),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    try:
        large = (
            json.dumps(dict(jsonrpc="2.0", method="ping", id="x" * 60000)).encode()
            + b"\n"
        )
        for _ in range(5):
            try:
                p.stdin.write(large)
                p.stdin.flush()
            except BrokenPipeError:
                break
        assert p.wait(timeout=10) != 0
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=10)
    evidence.finish("boundary fault checks")
    print("boundary faults, image controls, blocked stdout", evidence.path)
