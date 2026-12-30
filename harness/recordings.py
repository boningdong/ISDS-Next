"""Independent v1 fixture writer and simulator byte oracle (docs/recording.md)."""

import math
import struct
import zlib
from functools import lru_cache

HEADER = b"ISDSREC\n\x01\x00"


def pack(fmt, *values):
    return struct.pack("<" + fmt, *values)


def record(kind, payload):
    block = pack("BI", kind, len(payload)) + payload
    return block + pack("I", zlib.crc32(block))


def generated():
    data = bytearray(HEADER)
    for index in range(4):
        settings = pack("II", 1_000_000, 16000)
        payload = pack("BQQ", 0, 17, index + 1) + settings + b"\1" + settings
        payload += pack("BQBBBI", 1, index * 16000, 0, int(index != 0), 0, 2)
        for channel in (1, 2):
            samples = [
                math.sin(2 * math.pi * n / (400 // channel)) for n in range(16000)
            ]
            payload += pack("BI3sBBB", channel, 3, f"CH{channel}".encode(), 0, 0, 1)
            payload += pack("16000d", *samples)
        data.extend(record(1, payload))
    return bytes(data) + record(2, pack("Q", 4))


@lru_cache(maxsize=5)
def cycle(rate):
    # Settle a discrete RC recurrence independently of the closed-form simulator.
    samples = rate // 1_000_000
    length = 400 * samples
    decay = math.exp(-1 / (135 * samples))
    value = 0.0
    period = []
    for i in range(length * 16):
        high = 3.3 if i % length < 160 * samples else 0.0
        if i >= length * 15:
            period.append((high, value))
        value = decay * value + (1 - decay) * high
    return period


def verify_simulator(data):
    def check(ok):
        if not ok:
            raise ValueError("Invalid simulator recording")

    check(data.startswith(HEADER))
    offset = len(HEADER)
    number = first = session = None
    count = 0
    previous = None
    rates = set()
    while offset < len(data):
        check(len(data) - offset >= 9)
        kind, size = struct.unpack_from("<BI", data, offset)
        payload = data[offset + 5 : offset + 5 + size]
        check(
            size <= 16 << 20
            and record(kind, payload) == data[offset : offset + size + 9]
        )
        offset += size + 9
        if kind == 2:
            check(count and payload == pack("Q", count) and offset == len(data))
            return {
                "frames": count,
                "last": str(number),
                "session": str(session),
                "rates": sorted(rates),
            }
        check(kind == 1)
        fmt = "<BQQIIBIIBQBBBI"
        check(size >= struct.calcsize(fmt))
        (
            origin,
            sid,
            num,
            rate,
            n,
            applied,
            hz,
            length,
            known,
            start,
            elapsed,
            boundary,
            gaps,
            channels,
        ) = struct.unpack_from(fmt, payload)
        check(
            (origin, rate, n, applied, hz, length, known, elapsed, gaps, channels)
            == (0, rate, 16000, 1, rate, 16000, 1, 0, 0, 2)
            and rate in (1000000, 4000000, 8000000, 16000000, 48000000)
        )
        if count:
            check((sid, num) == (session, number + 1))
            check((start, boundary) == ((first + n, 1) if previous == rate else (0, 2)))
        else:
            check(boundary == (0 if num == 1 else 2 if start == 0 else 1))
        previous = rate
        rates.add(rate)
        period = cycle(rate)
        session, number, first = sid, num, start
        pos = struct.calcsize(fmt)
        for ch, name in enumerate((b"PWM input", b"RC output")):
            prefix = pack("BI", ch + 1, len(name)) + name + b"\0\0\1"
            check(payload.startswith(prefix, pos))
            pos += len(prefix)
            check(pos + 8 * n <= size)
            samples = struct.unpack_from("<16000d", payload, pos)
            check(
                all(
                    abs(x - period[(start + i) % len(period)][ch]) < 1e-10
                    for i, x in enumerate(samples)
                )
            )
            pos += 8 * n
        check(pos == size)
        count += 1
    raise ValueError("Missing end record")
