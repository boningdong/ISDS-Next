"""Independent scale-one Scope cursor oracle for the default split layout."""

import re


def destination(bounds, fraction, timebase):
    left, _, width, _ = bounds
    assert width >= 550 and left == int(left)
    # Truncate the absolute X request, then remove the canvas origin and axes.
    x = int(left + fraction * width) - int(left)
    span = 10 * timebase
    return x, span * (0.65 - (x - 58) / (width - 80))


def check_delta(text, expected):
    value = re.fullmatch(r"Δ ([0-9.]+)\s*µs", text)
    # The UI rounds the separation to one decimal place.
    assert value and abs(float(value[1]) - expected) <= 0.050001, (text, expected)


def check_line(plot, x):
    # A one-pixel stroke centered at integer x straddles two columns.
    # Require both edges against their immediate background in each channel.
    y0, y1 = 110, plot.height - 40
    gray = plot.convert("L").load()
    mid = (y0 + y1) // 2
    for start, end in ((y0, mid), (mid, y1)):
        hits = sum(
            min(gray[x - 2, y], gray[x + 1, y]) - max(gray[x - 1, y], gray[x, y]) >= 35
            for y in range(start, end)
        )
        assert hits > 0.65 * (end - start), (x, start, hits)


def controls():
    from PIL import Image

    x, expected = destination([10, 123, 1126, 736], 0.45, 200)
    assert x == 506
    check_delta("Δ 443.4 µs", expected)
    for column, delta in ((416, 615.5), (484, 485.5), (495, 464.4), (506, 443.4)):
        plot = Image.new("L", (1126, 736), 250)
        plot.paste(180, (column - 1, 76, column + 1, 703))
        for fn, args in (
            (check_line, (plot, x)),
            (check_delta, (f"Δ {delta} µs", expected)),
        ):
            try:
                fn(*args)
            except AssertionError:
                assert column != x
            else:
                assert column == x
