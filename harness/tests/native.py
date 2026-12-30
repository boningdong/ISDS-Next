"""Native acceptance through the public launcher. No in-process driver shortcuts."""

import asyncio
import json
import time
from .client import sdk, smoke
from .protocol import raw
from .scope import Scope
from ..evidence import output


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
    old = scope.node("grid")["ref"]
    token = c.state["snapshot"]
    await scope.pointer("gear")
    await c.call("keyboard", key="Escape", snapshot=token, error="STALE_SNAPSHOT")
    await scope.key("Escape")
    await c.call("pointer", action="click", ref=old, error="STALE_TARGET")
    assert scope.node("grid")["pressed"] == "true"
    token = c.state["snapshot"]
    await c.call("resize", width=940, height=700)
    await c.call("keyboard", key="Tab", snapshot=token, error="STALE_SNAPSHOT")
    await c.call(
        "pointer", action="click", ref=old, runId="0" * 32, error="STALE_GENERATION"
    )
    before = c.state["ui"]["document"]
    await c.call("recover", action="reload")
    assert c.state["ui"]["document"] != before
    await c.call("pointer", action="click", ref=old, error="STALE_TARGET")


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


async def load():
    for trial in range(2):
        for stalled in (False, True):
            async with sdk() as c:
                scope = Scope(c)
                await scope.simulator()
                await c.call("resize", width=1440, height=900)
                await scope.progress()
                start = time.monotonic()
                stats = []
                while time.monotonic() - start < 30:
                    t = time.monotonic()
                    result = await c.call("diagnostics")
                    stats.append(
                        [time.monotonic() - t, result["rssBytes"], result["cpuSeconds"]]
                    )
                    await asyncio.sleep(5 if stalled else 0.25)
                assert max(row[0] for row in stats) < 10
                await scope.shot()
                t = time.monotonic()
                await c.call("stop")
                assert time.monotonic() - t < 30
                print(
                    trial, stalled, "latency, RSS, CPU (app only)", stats[0], stats[-1]
                )


async def scenario(suite):
    if suite == "mcp":
        await smoke(True)
        await asyncio.to_thread(raw, True)
        return
    if suite == "lifecycle":
        return await lifecycle()
    if suite == "limits":
        return await load()
    async with sdk(recovery=suite in ("recovery", "identity")) as client:
        scope = Scope(client)
        if suite == "visual":
            from .visual import visual

            await visual(scope)
        else:
            await {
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
