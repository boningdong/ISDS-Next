"""Correlate a single XTEST drag with the page's passive pointer observations."""

import time
from ..container.preflight import require


def drag(ui, node, args, move, press, release, resize, observe):
    target = node["node"]
    prior = ui["pointerTrace"]
    since = prior[-1]["seq"] if prior else 0
    resizing = args["action"] == "resize_drag"
    trace = dict(
        document=ui["document"],
        target=target,
        bounds=node["bounds"],
        scale=ui["scale"],
        motions=[],
        observations=[],
    )
    result = {"drag": trace}
    deadline = time.monotonic() + 4

    def wait(stage, point):
        while time.monotonic() < deadline:
            current = observe()["ui"]
            require(current["document"] == ui["document"], "Document changed")
            events = [e for e in current["pointerTrace"] if e["seq"] > since]
            trace["events"] = events
            require(not events or events[0]["seq"] == since + 1, "Trace truncated")
            kinds = [e["type"] for e in events]
            require(not {"blur", "pointercancel"}.intersection(kinds), "Drag cancelled")
            require(kinds.count("pointerdown") <= 1, "Unexpected press")
            if "pointerdown" in kinds:
                events = events[kinds.index("pointerdown") :]
                down = events[0]
                require(
                    down["target"] == target and down["buttons"] == 1, "Wrong press"
                )
                require(
                    all(
                        e.get("pointer", down["pointer"]) == down["pointer"]
                        for e in events
                    ),
                    "Pointer changed",
                )
            captured = [n["node"] for n in current["nodes"] if n["captured"]]
            require(captured in ([], [target]), "Unexpected capture owner")
            active = bool(captured)
            held = stage in ("capture", "endpoint")
            if held or not resizing:
                require("resize" not in kinds, "Unexpected resize")
                require(
                    all(
                        ui[k] == current[k]
                        for k in ("view", "width", "height", "scale")
                    ),
                    "Layout changed",
                )
            if held:
                require(
                    "lostpointercapture" not in kinds and "pointerup" not in kinds,
                    "Early release",
                )
            moves = [
                e for e in events if e["type"] == "pointermove" and e["buttons"] == 1
            ]
            acquired = any(
                e["type"] == "gotpointercapture" and e["target"] == target
                for e in events
            )
            lost = any(
                e["type"] == "lostpointercapture" and e["target"] == target
                for e in events
            )
            if stage == "resize":
                ready = (
                    "resize" in kinds
                    and not active
                    and (current["width"], current["height"]) == (1400, 880)
                )
            elif stage == "release":
                ups = [e for e in events if e["type"] == "pointerup"]
                ready = (
                    lost
                    and not active
                    and len(ups) == 1
                    and not ups[0]["buttons"]
                    and ups[0]["client"] == point
                    and (resizing or ups[0]["target"] == target)
                )
            else:
                ready = (
                    moves
                    and moves[-1]["client"] == point
                    and moves[-1]["captured"] == held
                    and active == held
                    and (moves[-1]["target"] == target if held else lost)
                )
            if ready and acquired and "pointerdown" in kinds:
                require(time.monotonic() < deadline, "Drag deadline")
                delta = current.get("delta")
                trace["observations"].append(
                    dict(
                        stage=stage,
                        time=time.monotonic(),
                        seq=events[-1]["seq"],
                        delta=delta,
                        captured=active,
                    )
                )
                if resizing and not held:
                    require(delta == result["heldDelta"], "Cursor changed after resize")
                return delta
            time.sleep(0.02)
        raise RuntimeError("Missing DOM " + stage)

    try:
        a, b = args.get("x", 0.5), args.get("y", 0.5)
        try:
            trace["press"] = time.monotonic()
            press()
            for i in range(1, 11):
                require(time.monotonic() < deadline, "Drag deadline")
                px, py = move(
                    a + (args["toX"] - a) * i / 10, b + (args["toY"] - b) * i / 10
                )
                point = [px / ui["scale"], py / ui["scale"]]
                trace["motions"].append(dict(time=time.monotonic(), window=[px, py]))
                if i == 1:
                    wait("capture", point)
                if resizing and i == 5:
                    result["heldDelta"] = wait("endpoint", point)
                    resize()
                    wait("resize", point)
                time.sleep(0.015)
            wait("cancelled" if resizing else "endpoint", point)
        finally:
            trace["release"] = time.monotonic()
            release()
        wait("release", point)
    except Exception as exc:
        result["dragUncertain"] = str(exc)[:160]
        # Best effort only: never resend input or replace the original failure.
        try:
            final = observe()["ui"]
            if final["document"] == ui["document"]:
                trace["afterFailure"] = final["pointerTrace"]
        except Exception:
            trace["observationFailed"] = True
    return result
