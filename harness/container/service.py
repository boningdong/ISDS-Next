import json
import sys
from ..controller import Controller, Rejected
from ..native.application import Application
from .preflight import probe, ready
from pathlib import Path


def serve():
    checks = probe()
    proof = {p.name: p.read_text() for p in Path("/proof").iterdir()}
    print(json.dumps({"checks": checks, "proof": proof}), flush=True)
    if not ready(checks):
        return 2
    mode = sys.stdin.readline(32).strip()
    if not mode:
        return 0
    if mode not in ("normal", "recovery"):
        return 2
    controller = Controller(Application(mode == "recovery"))
    try:
        for line in sys.stdin:
            name, args = json.loads(line)
            try:
                response = controller.call(name, args)
            except Rejected as exc:
                response = {"rejected": str(exc)}
            except Exception as exc:
                response = {"failure": type(exc).__name__ + ": " + str(exc)[:240]}
            print(json.dumps(response), flush=True)
    finally:
        if controller.active:
            controller.call("stop", {})
    return 0


if __name__ == "__main__":
    sys.exit(serve())
