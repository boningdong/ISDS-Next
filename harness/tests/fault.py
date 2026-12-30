"""Boundary failures which must remain testable even on a host without Docker."""

import json
import subprocess
from .client import launch
from .fixture import Local
from .visual import negative
from .repeatability import edge_controls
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
    from . import cursor, drag
    from .pipe import interruptions

    cursor.controls()
    drag.controls()
    interruptions(False)
    quota()
    negative()
    edge_controls()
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
        Config=dict(
            User="10001:10001",
            Labels={"isds.run": "run", OWNER_KEY: owner()},
            Entrypoint=["sh", "harness/container/session.sh"],
            WorkingDir="/opt",
            Env=["LANG=C.UTF-8"],
        ),
        HostConfig=dict(
            NetworkMode="none",
            Privileged=False,
            IpcMode="private",
            CapDrop=["ALL"],
            SecurityOpt=["no-new-privileges"],
        ),
    )
    inspect_policy(info, "image", "run")
    for changed in (
        dict(User="0"),
        dict(Entrypoint=["sh"]),
        dict(Cmd=["extra"]),
        dict(Env=["WEBKIT_FORCE_SANDBOX=1"]),
        dict(Env=["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1"]),
        dict(Labels={"isds.run": "other"}),
        dict(ExposedPorts={"1234/tcp": {}}),
    ):
        rejects(
            inspect_policy,
            dict(info, Config={**info["Config"], **changed}),
            "image",
            "run",
        )
    rejects(inspect_policy, dict(info, Mounts=["host"]), "image", "run")
    from PIL import Image
    from ..native.application import painted

    ui = dict(
        scale=1,
        nodes=[
            dict(
                role="button", name="Simulator", reachable=True, bounds=[20, 20, 50, 50]
            )
        ],
    )
    image = Image.new("RGB", (100, 100))
    image.paste("white", (0, 0, 15, 15))
    assert not painted(image, ui, False)
    image.paste("white", (30, 30, 55, 55))
    assert painted(image, ui, False) and not painted(image, ui, True)
    from unittest.mock import Mock
    from ..native.application import Application
    from ..controller import Rejected

    app = Application.__new__(Application)
    state = dict(
        ui=dict(
            document=1,
            view=["Scope"],
            width=100,
            height=100,
            scale=1,
            style="space",
            palette="orbit",
        )
    )
    app.window = 1
    app.display = Mock()
    app.observe = Mock(return_value=state)
    app.display.capture.return_value = Image.new("RGB", (100, 100), "white")
    for expected in ("PAINT_PENDING", "STALE_SNAPSHOT"):
        try:
            app.execute("screenshot", {}, state, None)
        except Rejected as exc:
            assert str(exc) == expected
        else:
            raise AssertionError(expected)
        app.observe.assert_called_with(frame=True)
        app.observe.return_value = dict(ui=dict(state["ui"], document=2))
    app.display.capture.assert_called_once()
    for k, v in dict(
        Devices=["usb"],
        NetworkMode="bridge",
        Privileged=True,
        SecurityOpt=["seccomp=unconfined"],
        CapAdd=["ALL"],
        IpcMode="host",
        PidMode="host",
        UTSMode="host",
        PublishAllPorts=True,
        PortBindings={"1234/tcp": [{}]},
        Binds=["host"],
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


def quota():
    from unittest.mock import patch
    from ..controller import Rejected

    class Tracked(Local):
        def __init__(self, evidence, recovery):
            super().__init__(evidence, recovery)
            self.evidence = evidence

        def close(self):
            self.evidence.report("cleanup", {"active": self.active}, terminal=True)

    for field in ("MAX_FILES", "MAX_BYTES", "capture", "manifest"):
        runtime = Runtime(factory=Tracked)
        state = runtime.invoke("start", {})
        ev = runtime.evidence
        if field.startswith("MAX_"):
            # Shrink the ordinary allocation to one event while retaining the real reserve.
            if field == "MAX_FILES":
                ev.MAX_FILES = 6
            else:
                ev.MAX_BYTES = ev.total + ev.RESERVE + (11 << 20)
            runtime.invoke("snapshot", state)
            try:
                runtime.invoke("snapshot", state)
            except Rejected as e:
                assert str(e) == "EVIDENCE_FULL" and runtime.connection.active
            else:
                raise AssertionError("Admitted after quota")
            assert runtime.close()["stage"] == "stopped"
        elif field == "capture":
            runtime.connection.app.stop = lambda: runtime.connection.app.execute(
                "screenshot", {}, None, None
            )
            with patch.object(runtime, "save_image", side_effect=OSError("disk full")):
                rejects(runtime.close)
            assert runtime.failure == "CLEANUP_FAILED"
        else:
            with patch.object(ev, "finish", side_effect=OSError("read only")):
                rejects(runtime.close)
            assert runtime.stage == "failed" and runtime.failure == "MANIFEST_FAILED"
        assert not json.loads((ev.path / "cleanup.json").read_text())["active"]
        if field != "manifest":
            manifest = json.loads((ev.path / "manifest.json").read_text())
            assert (
                manifest["result"]["stage"] == runtime.stage
                and len(ev.files) <= ev.MAX_FILES
                and ev.total <= ev.MAX_BYTES
            )
