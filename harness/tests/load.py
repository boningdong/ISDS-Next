"""Matched active-owner trials. Only the native path measures the WebKit desktop."""

import json
import re
import time
from .pipe import connected
from ..evidence import Evidence, output


def counters(text):
    return [
        int(re.search(pattern, text)[1])
        for pattern in (r"Capture #(\d+)", r"Received (\d+)")
    ]


def start(client, native):
    state = client.tool("start")
    if native:
        client.click("Simulator")
        client.until(lambda s: s["session"]["owner"])
        client.tool("resize", width=1440, height=900)
        (footer,) = [
            n
            for n in client.state["ui"]["nodes"]
            if n["role"] == "summary" and re.fullmatch(r"1 MSa/s\s+16 kSa", n["name"])
        ]
        client.click(footer["name"])
        client.until(lambda s: "16000 samples/channel" in s["ui"]["text"])
    assert client.state["session"]["owner"]
    assert (client.state["ui"]["width"], client.state["ui"]["height"]) == (1440, 900)
    return state["runId"]


def trial(native, stalled):
    rows = []
    with connected(native, simulator=True) as c:
        run = start(c, native)
        begin = time.monotonic()
        while time.monotonic() - begin < 25:
            t = time.monotonic()
            data = c.tool("diagnostics")
            latency = time.monotonic() - t
            assert latency < 10
            row = dict(
                seconds=t - begin,
                latency=latency,
                progress=counters(data["ui"]["text"]),
                serverCpu=data["serverCpuSeconds"],
                serverPeak=data["serverPeakBytes"],
            )
            if native:
                row.update(appCpu=data["cpuSeconds"], appRSS=data["rssBytes"])
            rows.append(row)
            time.sleep(max(0, 0.25 - latency))
        assert all(a < b for a, b in zip(rows[0]["progress"], rows[-1]["progress"]))
        # The same request burst fits in stdin; its replies exceed the pipe capacity.
        # In the stalled case leave stdin open and do not touch stdout until exit.
        burst = time.monotonic()
        ids = [c.send("tools/list", {}) for _ in range(48)]
        if stalled:
            assert c.p.wait(timeout=35) != 0
            shutdown = time.monotonic() - burst
        else:
            for seq in ids:
                assert c.receive(seq)["tools"]
            time.sleep(max(0, 30 - (time.monotonic() - begin)))
            t = time.monotonic()
            assert c.tool("stop")["retired"]
            c.p.stdin.close()
            assert c.p.wait(timeout=30) == 0
            shutdown = time.monotonic() - t
        assert shutdown < 30
        path = output() / run
        result = json.loads((path / "manifest.json").read_text())["result"]
        stats = result["transport"]
        assert stats["mutationHighWater"] == 1 and 1 <= stats["writerHighWater"] <= 2
        assert result["retired"] and result["exit"] == 0
        last = counters(result["lastText"])
        assert all(a < b for a, b in zip(rows[-1]["progress"], last))
        if stalled:
            assert result["stage"] == "failed" and result["failure"] == "OUTPUT_FAILED"
            assert stats["blockedWrites"] and 4.9 <= stats["writerSeconds"] < 6
        else:
            assert result["stage"] == "stopped" and not result["failure"]
        if native:
            cleanup = json.loads((path / "cleanup.json").read_text())
            assert not cleanup["forced"] and cleanup["exit"] == 0
    with connected(native, simulator=True) as fresh:
        reopened = start(fresh, native)
        assert reopened != run
        initial = counters(fresh.state["ui"]["text"])
        fresh.until(
            lambda s: all(x < y for x, y in zip(initial, counters(s["ui"]["text"])))
        )
        assert fresh.tool("stop")["retired"]
    return dict(
        run=run,
        reopened=reopened,
        stalled=stalled,
        shutdownSeconds=shutdown,
        transport=stats,
        observations=rows,
        last=last,
    )


def load(native):
    evidence = Evidence("native load" if native else "offline Rust transport only")
    print(evidence.path, flush=True)
    for i in range(2):
        for stalled in (False, True):
            data = trial(native, stalled)
            evidence.report(f"trial-{i}-{'stalled' if stalled else 'responsive'}", data)
            print(
                i,
                stalled,
                data["run"],
                data["shutdownSeconds"],
                data["transport"],
                flush=True,
            )
    evidence.finish("matched 30 second trials")


if __name__ == "__main__":
    load(False)
