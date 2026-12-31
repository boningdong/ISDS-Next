"""Compare composited framebuffer pixels independently of DOM and Canvas drawing calls."""

import math
from PIL import Image, ImageChops, ImageColor, ImageDraw, ImageFilter

PALETTE = {
    "paper": ("#b32b46", "#075ab9"),
    "silver": ("#a8340b", "#1f2120"),
    "tungsten": ("#efb960", "#7bc1e6"),
    "graphite": ("#ff8956", "#f1f1eb"),
    "arc": ("#45f2ee", "#ff70b7"),
    "orbit": ("#a03910", "#126370"),
}


def region(image, node):
    x, y, w, h = node["bounds"]
    assert x >= 0 and y >= 0 and x + w <= image.width + 1 and y + h <= image.height + 1
    return image.crop((round(x), round(y), round(x + w), round(y + h)))


def color_mask(image, color, tolerance=14):
    channels = ImageChops.difference(image, Image.new("RGB", image.size, color)).split()
    return ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2]).point(
        lambda v: 255 if v < tolerance else 0
    )


def traces(plot, palette, style="space"):
    # Axes in the scale-one replay layouts, independent of the drawing commands.
    w, h = plot.size
    top = 76 if h >= 320 else (48 if style == "cyber" else 38)
    assert h >= 150
    half = (h - 33 - top) // 2
    for i, color in enumerate(PALETTE[palette]):
        band = plot.crop(
            (40 if w < 550 else 58, top + i * half, w - 22, top + (i + 1) * half)
        )
        mask = color_mask(band, color)
        columns, rows = mask.getprojection()
        assert sum(columns) > 0.55 * band.width and sum(rows) > 0.13 * half, (
            color,
            sum(columns),
            sum(rows),
        )
        assert mask.histogram()[255] < band.width * half * 0.18
        spans = []
        for j in range(10):
            part = mask.crop(
                (j * band.width // 10, 0, (j + 1) * band.width // 10, half)
            )
            x, y = part.getprojection()
            spans.append(sum(x) > 0.45 * part.width and sum(y) > 0.10 * half)
        assert sum(spans) >= 6, (color, spans)
        # 10 x 200 us at 1 MSa/s, centered on sample 8000. Each channel has
        # eight divisions at 1 V/div. Test the actual phase at pixel centers.
        period = (400, 200)[i]
        nearby = mask.filter(ImageFilter.MaxFilter(5))
        matches = 0
        for x in range(band.width):
            # Sample 8999 is one period before the exclusive right edge.
            sample = 7000 + 2000 * (x + 0.5) / band.width
            volts = math.sin(math.tau * sample / period)
            y = round(half * (0.5 - volts / 8) - 0.5)
            matches += bool(nearby.getpixel((x, y)))
        # Two pixels for rounding and stroke coverage; the floating measurements
        # obscure part of CH2. Require agreement over most of each channel.
        assert matches >= 0.65 * band.width, (color, matches, band.width)


def spectrum(image, node):
    plot = region(image, node)
    # 20 kHz full width, 62.5 Hz/bin at 1 MSa/s / 16k. Exclude the DC component.
    expected = 58 + round((plot.width - 80) * 2500 / 20000)
    radius = round((plot.width - 80) / 320) + 1
    mask = color_mask(plot, "#a03910", 25)
    heights = {}
    for x in range(58 + 2 * radius, plot.width - 22):
        column = mask.crop((x, 76, x + 1, plot.height - 33))
        box = column.getbbox()
        if box and column.histogram()[255] >= 3:
            heights[x] = column.height - box[1]
    peak = max(heights, key=heights.get, default=None)
    assert peak is not None and abs(peak - expected) <= radius, peak
    assert heights[peak] > 0.6 * (plot.height - 109)
    assert (
        sum(
            abs(x - expected) <= radius and y > heights[peak] * 0.45
            for x, y in heights.items()
        )
        >= 3
    )
    assert (
        max((v for x, v in heights.items() if abs(x - expected) > radius), default=0)
        < heights[peak] * 0.9
    )


def compare(a, b):
    assert a.size == b.size
    diff = ImageChops.difference(a, b)
    assert not diff.getbbox(), diff.getbbox()


def displaced():
    # Fixed 1000 x 640 graticule, five inverted and ten upright periods.
    # Translate either trace alone or both together, leaving the axes fixed.
    for channels in ((1, 2), (1,), (2,)):
        for dx, dy in ((0, 0), (0, 55), (130, 0)):
            frame = Image.new("RGB", (1080, 749))
            draw = ImageDraw.Draw(frame)
            for ch, color in enumerate(PALETTE["paper"], 1):
                base, amplitude = (236, 40) if ch == 1 else (556, -40)
                draw.line((58, base, 1057, base), fill="grey")
                sx, sy = (dx, dy) if ch in channels else (0, 0)
                draw.line(
                    [
                        (
                            58 + x + sx,
                            base + sy + amplitude * math.sin(math.tau * x * ch / 200),
                        )
                        for x in range(1000)
                    ],
                    fill=color,
                    width=2,
                )
            compare(frame, frame.copy())
            if not (dx or dy):
                traces(frame, "paper")
            else:
                yield traces, (frame, "paper")


def negative():
    swatches = Image.new("RGB", (1000, 500))
    for j, color in enumerate(PALETTE["orbit"]):
        for x, y in ((100, 100), (800, 200)):
            ImageDraw.Draw(swatches).rectangle(
                (x, y + j * 200, x + 12, y + 12 + j * 200), fill=color
            )
    dot = Image.new("RGB", swatches.size)
    dot.putpixel((173, 100), ImageColor.getrgb("#a03910"))
    wrong = dot.copy()
    for x, y in ((173, 170), (500, 90)):
        ImageDraw.Draw(wrong).rectangle((x - 2, y, x + 2, 455), fill="#a03910")
    canvas = dict(bounds=[0, 0, *dot.size])
    one = Image.new("RGB", swatches.size)
    ImageDraw.Draw(one).line(
        [(x, 175 + 25 * math.sin(x / 30)) for x in range(1000)], fill="#a03910", width=2
    )
    blank = Image.new("RGB", (128, 128))
    shifted = blank.copy()
    shifted.putpixel((10, 10), (255, 0, 0))
    missing = Image.new("RGB", (128, 128), "#a03910")
    for fn, args in (
        *displaced(),
        (traces, (swatches, "orbit")),
        (traces, (one, "orbit")),
        (traces, (one, "arc")),
        (spectrum, (dot, canvas)),
        (spectrum, (wrong, canvas)),
        (traces, (blank, "orbit")),
        (traces, (missing, "orbit")),
        (compare, (blank, shifted)),
    ):
        try:
            fn(*args)
        except AssertionError:
            continue
        raise AssertionError("Invalid visual accepted")


async def settled(scope, name, pressed=None, **expected):
    """Observe two consecutive matching states. Never repeat the input."""
    previous = None

    def ready(ui):
        nonlocal previous
        focused = next((n for n in ui["nodes"] if n["focused"]), None)
        if (
            not focused
            or name not in (focused["id"], focused["name"], focused.get("option"))
            or not focused["reachable"]
            or focused["disabled"]
            or focused["pressed"] != pressed
            or any(ui[k] != v for k, v in expected.items())
        ):
            previous = None
            return False
        state = (
            ui["document"],
            ui["view"],
            ui["focus"],
            ui["style"],
            ui["palette"],
            [(n["node"], n["bounds"], n["pressed"], n["value"]) for n in ui["nodes"]],
        )
        stable = state == previous
        previous = state
        return stable

    await scope.until(ready, (name, expected))


async def replay_pair(scope, style, palette, size):
    """Use the same repaint history and a fixed number of frames on every run."""
    canvas = "Two-channel oscilloscope"
    full = size == (1440, 900)
    gear = scope.node("gear")
    plot = scope.node(canvas)
    document = scope.ui["document"]
    generation = scope.c.state["session"]["generation"]

    def position(node, x, y):
        left, top, width, height = node["bounds"]
        return [int(left + x * width), int(top + y * height)]

    if full:
        assert gear["focused"] and scope.ui["focusVisible"]
        await scope.pointer("gear", "hover")
        await scope.until(
            lambda ui: ui["gearHovered"]
            and ui["pointerPosition"] == position(gear, 0.5, 0.5),
            "Settings hover",
        )
        assert scope.node("gear")["focused"] and scope.ui["focusVisible"]

    # The controller checks the actual element at this offset before dispatch.
    park = position(plot, 0.65, 0.55)
    await scope.pointer(canvas, "hover", x=0.65, y=0.55)
    await scope.until(
        lambda ui: ui["pointerPosition"] == park
        and ui["canvasHovered"]
        and not ui["gearHovered"],
        "pointer parked on plot",
    )

    def verify():
        ui = scope.ui
        assert ui["document"] == document and ui["scale"] == 1
        assert scope.c.state["session"]["generation"] == generation
        assert scope.c.state["session"]["player"] and "1/4" in ui["text"]
        assert "Recorded · Paused" in ui["text"]
        assert (ui["width"], ui["height"]) == size and ui["fonts"] == "loaded"
        assert (ui["style"], ui["palette"]) == (style, palette)
        assert (
            ui["pointerPosition"] == park
            and ui["canvasHovered"]
            and not ui["gearHovered"]
        )
        assert scope.node(canvas)["bounds"] == plot["bounds"]
        assert scope.node("gear")["bounds"] == gear["bounds"]
        if full:
            assert scope.node("gear")["focused"] and ui["focusVisible"]

    async def frame():
        image = await scope.shot()
        verify()
        assert image.size == size
        return image

    verify()
    # Three retained warm-up captures: allow the first presentation to change,
    # require the next two to agree before measuring a separate, single pair.
    await frame()
    ready = await frame()
    compare(ready, await frame())
    first = await frame()
    compare(ready, first)
    traces(region(first, plot), palette, style)
    compare(first, await frame())
    print(style, palette, size, "identical paired native frames")


async def visual(scope):
    negative()
    c = scope.c
    await c.call("start", replay=True)
    await scope.wait("1/4")
    assert (scope.ui["style"], scope.ui["palette"]) == ("space", "orbit")

    async def option(value):
        target = next(
            n
            for n in scope.ui["nodes"]
            if n.get("option") == value and n["role"] == "button"
        )
        assert target["reachable"] and not target["disabled"]
        await c.call("pointer", action="click", ref=target["ref"])
        field = "palette" if value in PALETTE else "style"
        await settled(scope, value, "true", **{field: value})

    async def settings():
        await scope.wait_control("gear")
        await scope.pointer("gear")
        await settled(scope, "Back")

    async def tab(name):
        await scope.pointer(name)
        await settled(scope, name, "true")

    for style in ("space", "lab", "cyber"):
        await c.call("resize", width=1440, height=900)
        for palette in PALETTE:
            await settings()
            await option(style)
            await option(palette)
            await scope.key("Escape")
            await settled(
                scope, "gear", "false", style=style, palette=palette, fonts="loaded"
            )
            await replay_pair(scope, style, palette, (1440, 900))
        for w, h in ((760, 480), (390, 844)):
            await c.call("resize", width=w, height=h)
            await scope.wait_control("Hide")
            assert (await scope.shot()).size == (w, h)
            scope.node("gear")
            # The floating measurements can cover the canvas center in compact mode.
            await scope.pointer("hide")
            await settled(scope, "Show")
            await replay_pair(scope, style, "orbit", (w, h))
            await scope.pointer("hide")
            await settled(scope, "Hide")
    await c.call("resize", width=1440, height=900)

    await settings()
    saved = {}
    def readings():
        return tuple(scope.node(key)["checked"] for key in ("Label icons", "Period"))

    for style, palette, changes in (
        ("space", "silver", ("Label icons",)),
        ("lab", "paper", ("Period",)),
        ("cyber", "graphite", ("Label icons", "Period")),
    ):
        await option(style)
        await option(palette)
        await tab("Measurements")
        assert readings() == (True, False)
        for key in changes:
            await scope.pointer(key)
            await settled(scope, key)
        saved[style] = (palette, readings())
        await tab("Appearance")
    assert len({v for _, v in saved.values()}) == 3
    await scope.key("Escape")
    await settled(scope, "gear", "false")
    await c.call("restart", replay=True)
    assert (scope.ui["style"], scope.ui["palette"]) == ("cyber", "graphite")
    await c.call("resize", width=1440, height=900)
    await settings()
    for style in ("cyber", "lab", "space"):
        await option(style)
        await tab("Measurements")
        assert (scope.ui["palette"], readings()) == saved[style]
        if style == "cyber":
            await scope.pointer("Reset measurements")
            await settled(scope, "Reset measurements")
            assert (
                readings() == (True, False)
                and scope.ui["palette"] == "graphite"
            )
        await tab("Appearance")
        if style == "cyber":
            await scope.pointer("Reset design")
            await settled(scope, "Reset design", palette="arc")
            assert scope.ui["palette"] == "arc"
