"""Compare fresh native replay runs, including every pixel of the controls."""

import io
import json

from PIL import Image, ImageChops, ImageFilter

from ..evidence import Evidence
from .visual import PALETTE, color_mask, compare, region


def pairs(run):
    frames = {}
    for path in sorted(run.glob("event-*.json")):
        event = json.loads(path.read_bytes())
        if event["tool"] != "screenshot":
            continue
        result = event["result"]
        ui = result["ui"]
        assert result["origin"] == [0, 0] and ui["scale"] == 1
        assert ui["fonts"] == "loaded"
        if ui["width"] != 1440 and any(n["name"] == "Hide" for n in ui["nodes"]):
            # Compact layout inspection before uncovering the plot.
            continue
        key = f"{ui['style']}-{ui['palette']}-{ui['width']}x{ui['height']}"
        # Compare focus on the actual control, not its per-document numeric ID.
        del ui["document"], ui["focus"]
        for node in ui["nodes"]:
            del node["ref"], node["node"]
        frames.setdefault(key, []).append(
            (run / result["image"]["artifact"]["name"], ui)
        )
    assert len(frames) == 24
    measured = {}
    for key, captures in frames.items():
        # Fixed roles, never select frames based on their pixel differences.
        transition, ready, confirmation, first, second = captures
        assert all(
            ui == first[1] for _, ui in (transition, ready, confirmation, second)
        ), key
        measured[key] = first, second
    return measured


def maximum(rgb):
    r, g, b = rgb.split()
    return ImageChops.lighter(r, ImageChops.lighter(g, b))


def edges(a, b, diff):
    delta = maximum(diff)
    histogram = delta.histogram()
    pixels = a.width * a.height
    changed = pixels - histogram[0]
    total = sum(i * count for i, count in enumerate(histogram))
    peak = delta.getextrema()[1]
    assert changed <= pixels * 0.01 and peak <= 80 and total <= pixels * 0.05, (
        changed,
        peak,
        total,
    )
    if changed:
        for image in (a, b):
            contrast = ImageChops.subtract(
                image.filter(ImageFilter.MaxFilter(3)),
                image.filter(ImageFilter.MinFilter(3)),
            )
            # A change requires an edge in BOTH images, even for a one-level delta.
            excess = ImageChops.subtract(delta, maximum(contrast))
            assert not excess.getbbox(), excess.getbbox()
    return dict(changed=changed, peak=peak, total=total)


def edge_controls():
    a = Image.new("RGB", (128, 128))
    a.paste("white", (64, 0, 128, 128))
    for x, level, allowed in ((63, 5, True), (62, 1, False), (63, 81, False)):
        b = a.copy()
        b.putpixel((x, 40), (level,) * 3)
        try:
            edges(a, b, ImageChops.difference(a, b))
        except AssertionError:
            assert not allowed
        else:
            assert allowed


def repeat(first, second):
    assert first != second
    evidence = Evidence("visual-comparison")
    print("visual comparison", evidence.path, flush=True)
    result = dict(runs=[first.name, second.name], passed=False)
    try:
        left, right = pairs(first), pairs(second)
        assert left.keys() == right.keys()
        for key in left:
            (a, ui), (a2, ui2) = left[key]
            (b, other), (b2, other2) = right[key]
            assert ui == ui2 == other == other2, key
            x, y = (Image.open(path).convert("RGB") for path in (a, b))
            assert x.size == y.size == (ui["width"], ui["height"])
            diff = ImageChops.difference(x, y)
            stream = io.BytesIO()
            diff.save(stream, "PNG")
            evidence.save(key + ".png", stream.getvalue())
            stats = edges(x, y, diff)
            canvas = next(n for n in ui["nodes"] if n["role"] == "canvas")
            for color in PALETTE[ui["palette"]]:
                compare(
                    color_mask(region(x, canvas), color),
                    color_mask(region(y, canvas), color),
                )
            evidence.report(key, dict(files=[p.name for p in (a, a2, b, b2)], **stats))
            print(key, stats)
        result["passed"] = True
    finally:
        evidence.finish(result)
