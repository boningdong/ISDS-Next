"""Interaction scripts only use public MCP observations and actions."""

import asyncio
import re
import time


class Scope:
    def __init__(self, client):
        self.c = client

    @property
    def ui(self):
        return self.c.state["ui"]

    def node(self, name):
        matches = [
            n
            for n in self.ui["nodes"]
            if name in (n["id"], n["name"]) and n["reachable"]
        ]
        if len(matches) != 1:
            raise AssertionError(
                (name, [(n["id"], n["name"]) for n in self.ui["nodes"]])
            )
        return matches[0]

    async def wait(self, text):
        await self.until(lambda ui: re.search(text, ui["text"]), text)

    async def until(self, ready, description):
        deadline = time.monotonic() + 6
        while not ready(self.ui):
            if time.monotonic() >= deadline:
                raise AssertionError((description, self.ui["text"]))
            await asyncio.sleep(0.1)
            await self.c.call("snapshot")

    async def wait_control(self, name):
        await self.until(
            lambda ui: any(
                n["reachable"] and not n["disabled"] and name in (n["id"], n["name"])
                for n in ui["nodes"]
            ),
            name,
        )

    async def pointer(self, name, action="click", **args):
        return await self.c.call(
            "pointer", ref=self.node(name)["ref"], action=action, **args
        )

    async def key(self, key):
        return await self.c.call("keyboard", key=key)

    async def shot(self):
        await self.c.call("screenshot")
        return self.c.image.convert("RGB")

    async def simulator(self):
        start = await self.c.call("start")
        assert start["discovery"] == 0 and start["factory"] == 1
        await self.pointer("Reconnect")
        await self.wait("Device disabled")
        assert self.c.state["factory"] == 2 and self.c.state["discovery"] == 0
        await self.pointer("Simulator")
        await self.wait("3.30 V")
        assert self.c.state["session"]["owner"] and self.c.state["discovery"] == 1
        assert any(
            n["role"] == "summary" and re.fullmatch(r"1 MSa/s\s+16 kSa", n["name"])
            for n in self.ui["nodes"]
        )

    async def progress(self):
        await self.pointer(
            next(
                n["name"]
                for n in self.ui["nodes"]
                if n["role"] == "summary" and "MSa/s" in n["name"]
            )
        )
        await self.wait("16000 samples/channel")
        observations = []
        for i in range(3):
            await self.shot()
            observations.append(
                tuple(
                    int(re.search(p, self.ui["text"])[1])
                    for p in (r"Session (\d+)", r"Capture #(\d+)", r"Received (\d+)")
                )
            )
            if i != 2:
                await asyncio.sleep(1)
        for (a, b, c), (d, e, f) in zip(observations, observations[1:]):
            assert a == d and b < e and c < f
        print("Session, Capture, Received", observations)
        return observations[0][0]

    async def choose(self, name, prefix, expected):
        # Keyboard selection avoids dispatching into an unverified native popup.
        if name == "rate":
            # WebKit doesn't wrap Tab from the last footer summary. Start just
            # before the select, restoring the original measurements visibility.
            await self.pointer("hide")
            await self.pointer("hide")
        for _ in range(12):
            if self.node(name)["focused"]:
                await self.key(prefix)
                for _ in range(30):
                    if self.node(name)["value"] == expected:
                        return
                    await asyncio.sleep(0.1)
                    await self.c.call("snapshot")
                raise AssertionError(("Selection not applied", self.node(name)))
            await self.key("Tab")
        raise AssertionError("Control not keyboard reachable")

    async def signals(self):
        await self.simulator()
        await self.progress()
        await self.pointer("speed")
        await self.key("End")
        await self.wait("1 s/div")
        await self.wait("Rolling · Sample time")
        await self.shot()
        number = int(re.search(r"Received (\d+)", self.ui["text"])[1])
        await self.until(lambda ui: int(re.search(r"Received (\d+)", ui["text"])[1]) > number + 15, "rolling progress")
        await self.shot()
        assert not (await self.c.call("diagnostics"))["recordings"]
        await self.pointer("reset")
        await self.wait("200 µs/div")
        for rate in (1, 4):
            if rate == 4:
                await self.choose("rate", "4", "4000000")
                # A select's innerText includes every option. Only the footer
                # describes the sampling rate of the frame currently displayed.
                for _ in range(30):
                    if any(
                        n["role"] == "summary" and "4 MSa/s" in n["name"]
                        for n in self.ui["nodes"]
                    ):
                        break
                    await asyncio.sleep(0.1)
                    await self.c.call("snapshot")
                else:
                    raise AssertionError("4 MSa/s never appeared in the live footer")
            for text in ("3.30 V", r"2\.50+ kHz", "2.09 V", "1.32 V"):
                await self.wait(text)
            await self.shot()
        await self.pointer("Trigger level")
        await self.key("End")
        await self.choose("Trigger mode", "n", "1")
        await self.wait("Waiting for trigger")
        await self.pointer("reset")
        await self.pointer("single")
        await self.wait("Simulated · Single")
        await self.pointer("Trigger level")
        await self.key("Up")
        await self.wait("Next:")
        await self.pointer("reset")
        await self.pointer("pause")
        await self.pointer("Spectrum")
        await self.pointer("cursor")
        await self.wait("Δ .*kHz")
        from .visual import spectrum

        spectrum(await self.shot(), self.node("Two-channel oscilloscope"))
        await self.pointer("Scope")

    async def prepare_canvas(self):
        canvas = "Two-channel oscilloscope"
        await self.c.call("resize", width=1440, height=900)
        before = self.ui
        bounds = self.node(canvas)["bounds"]
        # WebKit can report the new dimensions before delivering window.resize.
        # Wait for fonts and three animation frames before the first canvas input.
        image = await self.shot()
        assert image.size == (1440, 900)
        for ui in (before, self.ui):
            assert (ui["width"], ui["height"], ui["scale"]) == (1440, 900, 1)
        assert self.ui["fonts"] == "loaded"
        assert self.ui["document"] == before["document"]
        assert self.ui["view"] == before["view"]
        assert self.node(canvas)["bounds"] == bounds
        return canvas

    async def gestures(self):
        from .cursor import check_delta, check_line, destination
        from .visual import region, color_mask
        from PIL import ImageChops

        await self.simulator()
        canvas = await self.prepare_canvas()
        await self.pointer(canvas, x=0.7, y=0.5)
        await self.key("space")
        await self.wait("Paused")
        h = self.node(canvas)["bounds"][3]
        trigger = (76 + (h - 109) * (0.25 - 0.5 / 16)) / h
        await self.pointer(
            canvas, "drag", x=0.6, y=trigger, toX=0.6, toY=trigger + 0.06
        )
        await self.wait("Next:")
        await self.key("c")
        await self.wait("Δ 600 µs")
        assert self.ui["scale"] == 1 and "200 µs/div" in self.ui["text"]
        bounds = self.node(canvas)["bounds"]
        x, expected = destination(bounds, 0.45, 200)
        await self.pointer(canvas, "drag", x=0.35, y=0.4, toX=0.45, toY=0.4)
        await self.c.call("snapshot")
        check_delta(self.ui["delta"], expected)
        image = await self.shot()
        assert self.node(canvas)["bounds"] == bounds
        check_delta(self.ui["delta"], expected)
        check_line(region(image, self.node(canvas)), x)

        async def waveform():
            plot = region(await self.shot(), self.node(canvas))
            return color_mask(
                plot.crop((58, 76, plot.width - 22, (plot.height + 43) // 2)), "#a03910"
            )

        before = await waveform()
        await self.pointer(canvas, "drag", x=0.55, y=0.04, toX=0.65, toY=0.04)
        changed = ImageChops.difference(before, await waveform())
        assert (
            sum(changed.getprojection()[0]) > before.width * 0.25
            and changed.histogram()[255] > 500
        )
        initial = self.ui["delta"]
        result = await self.pointer(
            canvas, "resize_drag", x=0.45, y=0.4, toX=0.55, toY=0.4
        )
        assert (
            result["heldDelta"] and initial != result["heldDelta"] == self.ui["delta"]
        )
        check_delta(result["heldDelta"], destination(bounds, 0.5, 200)[1])
        await self.key("m")
        assert self.node("overlay")["pressed"] == "true"
        await self.key("d")
        await self.wait("Appearance")
        await self.key("Escape")
        assert self.node("gear")["focused"]
        old = self.node("Trigger level")["value"]
        await self.pointer("Trigger level", "drag", x=0.5, y=0.8, toX=0.5, toY=0.2)
        assert self.node("Trigger level")["value"] != old
        await self.c.call("resize", width=760, height=360)
        await self.wait_control("measurements")
        await self.pointer("measurements")
        await self.wait("3.30 V")
        await self.pointer("measurements")
        await self.shot()

    async def replay(self):
        await self.simulator()
        assert not (await self.c.call("diagnostics"))["recordings"]
        await self.pointer("record")
        await self.wait("· Recording")
        await self.pointer("pause")
        await self.pointer("gear")
        await self.key("Escape")
        await self.pointer("record")
        await self.pointer("library")
        await self.wait_control("Open .isds file")
        await self.wait(r"View .* frames")
        recorded = (await self.c.call("diagnostics"))["recordings"]
        assert len(recorded) == 1 and recorded[0]["frames"] >= 2
        await self.pointer(
            next(n["name"] for n in self.ui["nodes"] if n["name"].startswith("View "))
        )
        await self.wait("Recorded ·")
        await self.pointer("Next frame")
        await self.wait(f"2/{recorded[0]['frames']}")
        await self.shot()
        await self.pointer("Live")
        await self.wait("Simulated · Paused")
        for selection in ("cancel", "invalid", "fixture"):
            await self.pointer("library")
            await self.wait_control("Open .isds file")
            await self.c.call("prepare_dialog", selection=selection)
            await self.pointer("Open .isds file")
            await self.until(lambda ui: ui["view"][1] is None, "Recordings closed")
            if selection == "cancel":
                assert not self.c.state["session"]["player"]
            elif selection == "invalid":
                await self.wait("(?i)incomplete|invalid|truncated|failed")
            else:
                await self.wait("1/4")
                await self.pointer("pause")
                await self.wait("4/4")
        assert (await self.c.call("diagnostics"))["recordings"] == recorded
        result = await self.c.call("restart", replay=True)
        assert result["factory"] == result["discovery"] == 0
        await self.wait("1/4")
        await self.pointer("Frame", x=0.6)
        await self.wait("[23]/4")
        await self.shot()
