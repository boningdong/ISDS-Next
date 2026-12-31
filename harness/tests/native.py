"""Native acceptance through the public launcher. No in-process driver shortcuts."""

import asyncio
import json
from .client import sdk, smoke
from .protocol import raw
from .scope import Scope
from ..evidence import output


async def isolation(scope):
    await scope.simulator()
    c = scope.c
    live = await c.call("diagnostics")
    assert live["source"] == "linux-native"
    assert live["session"]["source"] == "Simulated"
    assert live["webkit"]["pid"] == live["process"]
    assert live["webkit"]["child"] == live["webProcess"]
    assert live["webkit"]["source"] == "application"
    assert live["webkit"]["sandbox"] in ("enabled", "disabled", "unknown")
    assert live["factory"] == 3 and live["discovery"] == 1
    await scope.progress()
    replay = await c.call("restart", replay=True)
    assert replay["painted"] and replay["process"] != live["process"]
    assert replay["session"]["player"] and not replay["session"]["owner"]
    assert replay["factory"] == replay["discovery"] == 0
    await scope.shot()


async def lifecycle():
    from .pipe import interruptions

    await asyncio.to_thread(interruptions, True)
    async with sdk() as a, sdk() as b:
        first, second = Scope(a), Scope(b)
        await asyncio.gather(first.simulator(), second.simulator())
        assert a.state["runId"] != b.state["runId"]
        initial = await first.progress()
        await a.call("cancel_close")
        await first.wait(f"Session {initial}")
        await first.pointer("record")
        await first.wait("· Recording")
        await a.call("restart")
        await first.pointer("Simulator")
        await first.wait("3.30 V")
        assert initial != await first.progress()
        assert (await a.call("diagnostics"))["recordings"]
        assert (await a.call("stop"))["retired"]
        await second.shot()
        assert (await b.call("stop"))["exit"] == 0


async def identity(scope):
    await scope.simulator()
    c = scope.c
    await c.call("resize", width=1440, height=900)
    assert not any(n["name"] in ("Dock", "Float") for n in scope.ui["nodes"])
    plot = scope.node("Two-channel oscilloscope")
    x, y, w, h = plot["bounds"]
    a, b, u, v = scope.node("hide")["bounds"]
    count = c.state["inputs"]
    await c.call(
        "pointer",
        action="click",
        ref=plot["ref"],
        x=(a + u / 2 - x) / w,
        y=(b + v / 2 - y) / h,
        error="COVERED_TARGET",
    )
    assert (await c.call("diagnostics"))["inputs"] == count + 1
    assert scope.node("hide")["name"] == "Hide"
    await scope.pointer("hide")
    await scope.wait_control("Show")
    old = scope.node("grid")["ref"]
    token = c.state["snapshot"]
    await scope.pointer("gear")
    await c.call("keyboard", key="Escape", snapshot=token, error="STALE_SNAPSHOT")
    await scope.pointer("Measurements")
    checked = scope.node("Label icons")["checked"]
    assert type(checked) is bool
    await scope.pointer("Label icons")
    assert scope.node("Label icons")["checked"] is not checked
    await scope.key("Escape")
    await c.call("pointer", action="click", ref=old, error="STALE_TARGET")
    assert scope.node("grid")["pressed"] == "true"
    token = c.state["snapshot"]
    await c.call("resize", width=940, height=700)
    await c.call("keyboard", key="Tab", snapshot=token, error="STALE_SNAPSHOT")
    await c.call(
        "pointer", action="click", ref=old, runId="0" * 32, error="STALE_GENERATION"
    )
    await scope.pointer("library")
    await scope.wait_control("Open .isds file")
    await c.call("prepare_dialog", selection="fixture")
    before = c.state["ui"]["document"]
    await c.call("recover", action="reload")
    await scope.wait("3.30 V")
    assert c.state["ui"]["document"] != before
    await c.call("pointer", action="click", ref=old, error="STALE_TARGET")
    await scope.pointer("library")
    await scope.wait_control("Open .isds file")
    await scope.pointer("Open .isds file")
    await asyncio.sleep(0.3)
    assert not (await c.call("snapshot"))["session"]["player"]


async def recovery(scope):
    await scope.simulator()
    c = scope.c
    await scope.pointer("record")
    await scope.wait("· Recording")
    await c.call("recover", action="crash")
    assert (await c.call("status"))["stage"] == "failed"
    await c.call("restart")
    await scope.pointer("Simulator")
    await scope.wait("3.30 V")
    assert not (await c.call("diagnostics"))["recordings"]
    await scope.shot()

    async def record():
        await scope.pointer("record")
        await scope.wait("· Recording")
        await asyncio.sleep(0.35)
        assert c.state["session"]["recording"]

    async def finish():
        await scope.pointer("record")
        for _ in range(30):
            await asyncio.sleep(0.1)
            if not (await c.call("snapshot"))["session"]["recording"]:
                return (await c.call("diagnostics"))["recordings"]
        raise AssertionError("Recording did not finish")

    await record()
    prior = await finish()
    assert len(prior) == 1 and prior[0]["frames"] >= 2
    await record()
    await c.call("recover", action="finalization")
    await scope.wait("Shutdown failed: choose a new recording path")
    assert (await c.call("diagnostics"))["recordings"] == prior
    await scope.shot()
    await c.call("restart")
    await scope.pointer("Simulator")
    await scope.wait("3.30 V")
    await record()
    after = await finish()
    assert (
        len(after) == 2
        and prior[0] in after
        and all(item["frames"] >= 2 for item in after)
    )


async def scenario(suite):
    if suite == "mcp":
        await smoke(True)
        await asyncio.to_thread(raw, True)
        return
    if suite == "lifecycle":
        return await lifecycle()
    if suite == "limits":
        from .load import load

        return await asyncio.to_thread(load, True)
    if suite == "visual":
        from .repeatability import repeat

        first = await run_native(suite)
        second = await run_native(suite)
        return repeat(first, second)
    await run_native(suite)


async def run_native(suite):
    async with sdk(recovery=suite in ("recovery", "identity")) as client:
        scope = Scope(client)
        if suite == "visual":
            from .visual import visual

            await visual(scope)
        else:
            await {
                "isolation": isolation,
                "simulator": Scope.signals,
                "interaction": Scope.gestures,
                "identity": identity,
                "replay": Scope.replay,
                "recovery": recovery,
            }[suite](scope)
        assert (await client.call("list_artifacts"))["files"]
        await client.call("stop")
        run = output() / client.state["runId"]
        assert not json.loads((run / "cleanup.json").read_text())["forced"]
        print(suite, run)
        return run
