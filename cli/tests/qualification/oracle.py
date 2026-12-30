"""Independent fixed-preset wire, signal, v1, and JSON checks."""

import itertools
import struct
import zlib
from collections import deque
from decimal import Decimal, localcontext


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


COMMANDS = [
    "02ff120000000000",
    "0201010000000000",
    "0202010000000000",
    "02ff080400000040420f00",
    "020106020000002e05",
    "020206020000002e05",
    "020104020000006e00",
    "020204020000006e00",
    "0201190000000000",
    "0202190000000000",
    "02ff020048000000",
    "0202100000000000",
    "0201100000000000",
]
SETTINGS = {"rate_hz": 1000000, "samples_per_channel": 16384}


def screen(codes):
    require(len(codes) == 32768, "sample count")
    a, b = codes[::2], codes[1::2]
    lo, hi = min(a), max(a)
    span = hi - lo
    require(0 < lo < hi < 255 and span >= max(20, 4 * (max(b) - min(b))), "span")
    low = sum((x - lo) * 10 <= span for x in a)
    high = sum((hi - x) * 10 <= span for x in a)
    require(min(low, high) >= 6000 and (low + high) * 100 >= 95 * len(a), "bands")
    for i, values in enumerate((a, b)):
        base = min(values)
        width = max(values) - base
        armed = False
        rises = []
        for n, value in enumerate(values):
            level = (value - base) * 10
            if level < width * 3:
                armed = True
            elif armed and level > width * 7:
                rises.append(n)
                armed = False
        periods = [950 <= y - x <= 1050 for x, y in itertools.pairwise(rises)]
        if i == 0:
            require(len(periods) >= 8 and all(periods), "reference")
        else:
            require(
                all(len(list(g)) < 8 for good, g in itertools.groupby(periods) if good),
                "competing reference",
            )


def transaction(trace, identify):
    require(not trace["truncated"] and trace["error"] is None, "incomplete")
    rows = [s.split(" ", 1) for s in trace["rows"]]
    times = [int(t) for t, _ in rows]
    require(times == sorted(times), "time order")
    events = deque(rows)

    def expect(text):
        t, value = events.popleft()
        require(value == text, f"expected {text}")
        return int(t)

    deadlines = {}

    def transfer(route, size=None, phase="Setup", pending=0, command=None):
        def timing(event, remaining):
            t, line = events.popleft()
            fields = line.split()
            require(
                fields[:4] == ["transfer", phase, route, str(remaining)] and fields[5:] == [event],
                "transfer",
            )
            left = int(fields[4])
            budget = {"Stop2": 1250000000, "Stop1": 2000000000}.get(phase, 5000000000)
            require(1000000 <= left <= budget, "budget")
            key = "hello" if handshake else "off" if phase.startswith("Stop") else "capture"
            end = int(t) + left + (750000000 if phase == "Stop2" else 0)
            # Timestamping follows the driver's own clock sample.
            require(abs(deadlines.setdefault(key, end) - end) <= 1000000, "deadline reset")
            return int(t)

        start = timing("Start", pending)
        if command:
            expect("command [" + ", ".join(bytes.fromhex(command).hex(" ").split()) + "]")
        _, row = events.popleft()
        prefix = {"Write": "sent", "Read": "received", "Samples": "sample"}[route] + " bytes: "
        require(row.startswith(prefix), "endpoint")
        n = int(row[len(prefix) :])
        require(n > 0 and (size is None or n == size), "length")
        timing(f"Complete({n})", pending - n if route == "Samples" else pending)
        return start, n

    expect("claim attempt: 0")
    expect("Logic d4a2:5661 claimed interface: 0")
    handshake = True
    for size in (10, 5):
        transfer("Write", size)
        transfer("Read", size)
    transfer("Write", 10)
    total = fragments = 0
    while total < 299:
        total += transfer("Read")[1]
        fragments += 1
    require(total == 299 and fragments > 1, "fragmentation")
    expect("descriptor accepted")
    transfer("Write", 1)
    transfer("Read", 1)
    handshake = False
    if not identify:
        expect("gain qualification=true")
        names = [
            "scope start",
            "channel enable",
            "channel enable",
            "sample rate",
            "coarse gain",
            "coarse gain",
            "fine gain",
            "fine gain",
            "DC coupling",
            "DC coupling",
            None,
            "CH2 off",
            "CH1 off",
        ]
        settled = None
        for i, (command, name) in enumerate(zip(COMMANDS, names, strict=True)):
            phase = {10: "Request", 11: "Stop2", 12: "Stop1"}.get(i, "Setup")
            if i >= 11:
                expect(f"attempt {name}: 1")
            start, _ = transfer("Write", len(command) // 2, phase, 36864 if i == 10 else 0, command)
            if i == 10:
                require(settled is not None and start - settled >= 5000000, "settle")
                expect("capture requested: 1")
                pending = 36864
                while pending > 0:
                    pending -= transfer("Samples", phase="Samples", pending=pending)[1]
                require(pending == 0, "pending bytes")
                expect("sample transfer complete: 1")
                continue
            transfer("Read", 4, phase)
            while events and events[0][1] == "heartbeat":
                expect("heartbeat")
                transfer("Write", 8, phase)
                transfer("Read", 4, phase)
            header = ", ".join(bytes.fromhex(command[:6]).hex(" ").split())
            expect(f"{name} expected=[{header}] length=4 matched status=01 ordinary")
            settled = expect(f"{name}: 1")
    expect("release attempt: 0")
    expect("released interface: 0")
    if rows[-2][1] == "fixture drop":
        expect("fixture drop")
    expect("port dropped")
    require(not events, "trailing events")


def recording(blob, session, originals):
    """Require exactly the v1 bytes for both original inputs, including EOF."""

    def record(kind, payload):
        data = struct.pack("<BI", kind, len(payload)) + payload
        return data + struct.pack("<I", zlib.crc32(data))

    expected = b"ISDSREC\n\x01\x00"
    require(len(originals) == 2, "original count")
    for n, raw in enumerate(originals, 1):
        sec, ns = divmod(raw["elapsed_ns"], 10**9)
        body = struct.pack("<BQQIIBBBQIBBI", 1, session, n, 1000000, 16384, 0, 0, 1, sec, ns, 3, 1, 2)
        for ch in (1, 2):
            body += struct.pack("<BI", ch, 3) + f"CH{ch}".encode()
            body += b"\1\4\0\0\0wide\2\0\0\0DC\0\0" + bytes(raw["codes"][ch - 1 :: 2])
        expected += record(1, body)
    expected += record(2, struct.pack("<Q", 2))
    require(blob == expected, "v1 content")


def output(result, session, n, raw, channel=None, replay=False):
    common = {
        "capture_id": {"origin": "device", "session": str(session), "number": str(n)},
        "requested": SETTINGS,
        "applied": None,
        "first_index": None,
        "host_elapsed_us": raw["elapsed_ns"] // 1000,
        "preceding": "unknown",
        "within": "unknown",
    }
    if replay:
        sec, ns = divmod(raw["elapsed_ns"], 10**9)
        common.update(
            frame=str(n),
            frames="2",
            format_version=1,
            host_elapsed={"seconds": str(sec), "nanoseconds": ns},
        )
    channels = [
        {
            "id": i,
            "label": f"CH{i}",
            "requested": {"gain": "wide", "coupling": "DC"},
            "applied": None,
            "unit": "adc_code",
        }
        for i in (1, 2)
    ]
    if channel is None:
        common["channels"] = [dict(c, samples=raw["codes"][i::2]) for i, c in enumerate(channels)]
    else:
        values = raw["codes"][channel - 1 :: 2]
        with localcontext() as ctx:
            ctx.prec = 50
            stats = result["measurement"]["statistics"]
            mean = Decimal(sum(values)) / len(values)
            rms = (Decimal(sum(v * v for v in values)) / len(values)).sqrt()
            for key, expected in [("mean", mean), ("rms", rms)]:
                require(abs(Decimal(str(stats[key])) - expected) <= Decimal("1e-9"), key)
        common.update(
            channel=channels[channel - 1],
            measurement={
                "interval": [0, 16384],
                "pulse": {"unavailable": "raw_codes"},
                "quality": {
                    "clipping": "unknown",
                    "rail_hit": 0 in values or 255 in values,
                    "clock_unconfirmed": True,
                    "continuity_unknown": True,
                },
                "statistics": {
                    "unit": "adc_code",
                    "mean": stats["mean"],
                    "rms": stats["rms"],
                    "peak_to_peak": max(values) - min(values),
                },
            },
        )
    require(result == common, "JSON result")
