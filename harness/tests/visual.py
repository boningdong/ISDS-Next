"""Compare composited framebuffer pixels independently of DOM and Canvas drawing calls."""

import asyncio
from PIL import Image, ImageChops, ImageColor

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


def traces(plot, palette):
    for color in PALETTE[palette]:
        reference = Image.new("RGB", plot.size, ImageColor.getrgb(color))
        channels = ImageChops.difference(plot, reference).split()
        mask = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2]).point(
            lambda v: 255 if v < 14 else 0
        )
        box = mask.getbbox()
        assert box and box[2] - box[0] > plot.width * 0.45 and box[3] - box[1] > 10, (
            color,
            box,
        )
        assert mask.histogram()[255] > 100


def spectrum(image, node):
    plot = region(image, node)
    # 20 kHz full width, 62.5 Hz/bin at 1 MSa/s / 16k. Exclude the DC component.
    expected = 58 + round((plot.width - 80) * 2500 / 20000)
    radius = round((plot.width - 80) / 320) + 1
    pixels = plot.load()
    color = ImageColor.getrgb("#a03910")
    assert any(
        max(abs(a - b) for a, b in zip(pixels[x, y], color)) < 25
        for x in range(expected - radius, expected + radius + 1)
        for y in range(76, plot.height // 2)
    )


def compare(a, b):
    assert a.size == b.size
    diff = ImageChops.difference(a, b)
    assert not diff.getbbox(), diff.getbbox()


def negative():
    blank = Image.new("RGB", (128, 128))
    shifted = blank.copy()
    shifted.putpixel((10, 10), (255, 0, 0))
    missing = Image.new("RGB", (128, 128), "#a03910")
    for fn, args in (
        (traces, (blank, "orbit")),
        (traces, (missing, "orbit")),
        (compare, (blank, shifted)),
    ):
        try:
            fn(*args)
        except AssertionError:
            continue
        raise AssertionError("Invalid visual accepted")


async def visual(scope):
    negative()
    c = scope.c
    await c.call("start", replay=True)
    await scope.wait("1/4")
    assert (scope.ui["style"], scope.ui["palette"]) == ("space", "orbit")
    for style in ("space", "lab", "cyber"):
        await c.call("resize", width=1440, height=900)
        for palette in PALETTE:
            await scope.pointer("gear")
            for option in (style, palette):
                target = next(
                    n
                    for n in scope.ui["nodes"]
                    if n.get("option") == option and n["role"] == "button"
                )
                await c.call("pointer", action="click", ref=target["ref"])
            await scope.key("Escape")
            assert scope.node("gear")["focused"]
            await asyncio.sleep(0.3)
            first = await scope.shot()
            assert scope.ui["fonts"] == "loaded"
            assert (scope.ui["style"], scope.ui["palette"]) == (style, palette)
            traces(region(first, scope.node("Two-channel oscilloscope")), palette)
            compare(first, await scope.shot())
            print(style, palette, "identical paired native frames")
        for w, h in ((760, 480), (390, 844)):
            await c.call("resize", width=w, height=h)
            await asyncio.sleep(0.2)
            assert (await scope.shot()).size == (w, h)
            scope.node("gear")
            # The floating measurements can cover the canvas center in compact mode.
            await scope.pointer("hide")
            await asyncio.sleep(0.2)
            clear = await scope.shot()
            traces(region(clear, scope.node("Two-channel oscilloscope")), "orbit")
            compare(clear, await scope.shot())
            await scope.pointer("hide")
    await c.call("resize", width=1440, height=900)
    await scope.pointer("gear")
    await scope.pointer("Measurements")
    await scope.pointer("opacity", x=0.4)
    saved = scope.node("opacity")["value"]
    await scope.key("Escape")
    await c.call("restart", replay=True)
    assert (scope.ui["style"], scope.ui["palette"]) == ("cyber", "orbit")
    await c.call("resize", width=1440, height=900)
    await scope.pointer("gear")
    await scope.pointer("Measurements")
    assert scope.node("opacity")["value"] == saved
    await scope.pointer("Reset measurements")
    assert scope.node("opacity")["value"] == "80"
