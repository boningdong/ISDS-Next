import asyncio
import json
import subprocess
from .client import launch, smoke
from .fixture import Fixture
from ..controller import Controller, Rejected
from ..evidence import output


def raw(native=False):
    p = subprocess.Popen(launch(native), stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def request(method, params=None, id=1):
        message = dict(jsonrpc="2.0", method=method, params=params or {})
        if id is not None:
            message["id"] = id
        p.stdin.write(json.dumps(message).encode() + b"\n")
        p.stdin.flush()
        if id is not None:
            result = json.loads(p.stdout.readline())
            assert result["id"] == id
            return result

    try:
        for bad in (b"{", b'{"id":1,"id":2}', b"NaN"):
            p.stdin.write(bad + b"\n")
            p.stdin.flush()
            assert json.loads(p.stdout.readline())["error"]["code"] == -32700
        assert request("tools/list")["error"]["code"] == -32002
        request(
            "initialize",
            dict(clientInfo={}, protocolVersion="2025-06-18", capabilities={}),
        )
        request("notifications/initialized", id=None)
        assert request("tools/call", dict(name="shell"))["error"]["code"] == -32602
        request("tools/call", dict(name="desktop_start"), id=None)
        for arg in ("command", "path", "url", "pid", "script", "key", "env"):
            bad = request(
                "tools/call", dict(name="desktop_start", arguments={arg: "../unsafe"})
            )
            assert bad["result"]["isError"]
        result = request("tools/call", dict(name="desktop_start"))["result"][
            "structuredContent"
        ]
        assert result["stage"] == "running"
        if not native:
            args = {k: result[k] for k in ("runId", "generation", "snapshot")}
            action = dict(name="desktop_keyboard", arguments=dict(**args, key="Tab"))

            def rpc(id, method, params):
                packet = dict(jsonrpc="2.0", method=method, params=params)
                if id:
                    packet["id"] = id
                return json.dumps(packet).encode() + b"\n"

            p.stdin.write(
                rpc(10, "tools/call", action)
                + rpc(11, "tools/call", action)
                + rpc(None, "notifications/cancelled", {"requestId": 10})
            )
            p.stdin.flush()
            assert (
                json.loads(p.stdout.readline())["result"]["structuredContent"]["error"][
                    "code"
                ]
                == "BUSY"
            )
            assert request("ping", id=12)["result"] == {}
        p.stdin.close()
        assert p.wait(timeout=30) == 0
        assert p.stdout.read() == b""
        manifest = json.loads(
            (output() / result["runId"] / "manifest.json").read_text()
        )
        assert manifest["result"]["stage"] == "stopped"
        print("raw framing, refusals and EOF", result["runId"])
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=35)


def identity():
    from unittest.mock import Mock

    for key, code in (("disabled", "STALE_FOCUS"), ("covered", "COVERED_TARGET")):
        app = Fixture()
        ctl = Controller(app)
        old = ctl.call("start", {})
        setattr(app, key, True)
        try:
            if key == "disabled":
                ctl.call("keyboard", dict(snapshot=old["snapshot"], key="Tab"))
            else:
                ctl.call(
                    "pointer",
                    dict(
                        snapshot=old["snapshot"],
                        ref=old["ui"]["nodes"][0]["ref"],
                        x=0.343,
                        y=0.684,
                    ),
                )
        except Rejected as exc:
            assert str(exc) == code and ctl.inputs == app.count == 0
        else:
            raise AssertionError(key)

    failed = Fixture()
    failed.stop = Mock(side_effect=TimeoutError("modal"))
    controller = Controller(failed)
    controller.call("start", {})
    try:
        controller.call("stop", {})
    except TimeoutError:
        pass
    else:
        raise AssertionError("Shutdown failure was hidden")
    assert not controller.active
    failed.stop.assert_called_once()
    for field, code in (
        ("window", "STALE_SNAPSHOT"),
        ("document", "STALE_SNAPSHOT"),
        ("pid", "STALE_SNAPSHOT"),
        ("width", "LAYOUT_CHANGED"),
        ("focus", "LAYOUT_CHANGED"),
        ("control", "STALE_TARGET"),
    ):
        app = Fixture()
        ctl = Controller(app)
        old = ctl.call("start", {})
        app.picker = "fixture"
        setattr(app, field, getattr(app, field) + 1)
        try:
            ctl.call(
                "pointer",
                dict(ref=old["ui"]["nodes"][0]["ref"], snapshot=old["snapshot"]),
            )
        except Rejected as e:
            assert str(e) == code and not app.count
            if code == "STALE_SNAPSHOT":
                assert app.picker is None
        else:
            raise AssertionError(field)
    print("stale window, document, process, geometry, focus, recycled target: no input")


async def picker():
    from .fixture import Local, Runtime, Server

    runtime = Runtime(factory=Local)
    server = Server(runtime)
    server.phase = "ready"
    state = runtime.invoke("start", {})
    ctl = runtime.connection
    try:
        for step in ("cancel", "navigate", "restart"):
            args = {k: state[k] for k in ("snapshot", "generation", "runId")}
            args["selection"] = "fixture"
            if step == "cancel":
                await server.dispatch(
                    dict(
                        jsonrpc="2.0",
                        id=10,
                        method="tools/call",
                        params=dict(name="desktop_prepare_dialog", arguments=args),
                    )
                )
                await server.dispatch(
                    dict(
                        jsonrpc="2.0",
                        method="notifications/cancelled",
                        params=dict(requestId=10),
                    )
                )
                await server.work
                assert server.cancelled and ctl.snapshot is None
            else:
                runtime.invoke("prepare_dialog", args)
                assert ctl.app.picker == "fixture"
                if step == "navigate":
                    ctl.app.document += 1
                else:
                    state = runtime.invoke("restart", args)
                    args["generation"] = state["generation"]
            state = runtime.invoke("snapshot", args)
            assert ctl.app.picker is None
    finally:
        runtime.close()


def test():
    asyncio.run(picker())
    identity()
    raw()
    result = subprocess.run(
        launch(False), input=b"x" * 65537 + b"\n", capture_output=True, timeout=10
    )
    assert result.returncode != 0 and not result.stdout
    asyncio.run(smoke(False))
