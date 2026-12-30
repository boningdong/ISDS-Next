"""Process-local commands and lifetime of a single packaged offline desktop."""

import base64
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time
from ..container.preflight import require, isolated_web_process
from ..recordings import generated, verify_simulator
from .display import Display


def png(image):
    data = io.BytesIO()
    image.save(data, format="PNG")
    return base64.b64encode(data.getvalue()).decode()


class Application:
    def __init__(self, recovery):
        self.recovery = recovery
        self.display = Display()
        self.home = Path(tempfile.mkdtemp(prefix="isds-test-", dir="/tmp"))
        (self.home / "isds-offline.fixture").touch()
        data = generated()
        (self.home / "fixture.isds").write_bytes(data)
        (self.home / "invalid.isds").write_bytes(data[:-16])
        self.process = None
        self.picker = self.home / "picker"

    def send(self, word):
        self.process.stdin.write((word + "\n").encode())
        self.process.stdin.flush()

    def line(self, timeout):
        require(
            select.select([self.process.stdout], [], [], timeout)[0], "Desktop timeout"
        )
        line = self.process.stdout.readline(262146)
        require(line.endswith(b"\n"), "Desktop disconnected")
        return line.strip()

    def launch(self, replay):
        require(
            self.process is None or self.process.poll() is not None, "Already running"
        )
        self.picker.unlink(missing_ok=True)
        args = ["/usr/bin/isds-desktop"]
        subprocess.run(
            ["sha256sum", "--quiet", "-c", "/proof/payload.sha256"], cwd="/", check=True
        )
        env = dict(os.environ, HOME=str(self.home))
        if self.recovery:
            env["ISDS_HARNESS_RECOVERY"] = "1"
        if replay:
            args.append("--offline")
            self.prepare("fixture")
        self.process = subprocess.Popen(
            args, cwd=self.home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        require(self.line(10) == b"sandbox:enabled", "Unverified WebKit context")
        end = time.monotonic() + 12
        while time.monotonic() < end:
            try:
                self.window = self.display.window(self.process.pid, "ISDS Next")
                isolated_web_process(self.process.pid)
                break
            except RuntimeError:
                time.sleep(0.1)
        else:
            raise RuntimeError("Missing window or isolated web process")
        self.display.focus(self.window)
        while time.monotonic() < end:
            data = self.observe()
            if (
                data["session"]["player"]
                if replay
                else "Device disabled" in data["ui"]["text"]
            ):
                require(
                    data["discovery"] == 0 and not (self.home / ".isds.lock").exists(),
                    "Unexpected election",
                )
                return data
            time.sleep(0.1)
        raise RuntimeError("Startup state missing")

    def observe(self, point=None):
        require(self.process.poll() is None, "Application exited")
        win = self.display.window(self.process.pid, "ISDS Next")
        require(win == self.window, "Window replaced")
        geo = self.display.check(win)
        self.send("observe" if point is None else "hit " + json.dumps(point))
        result = json.loads(self.line(3))
        ui = result["ui"]
        require(
            (ui["width"] * ui["scale"], ui["height"] * ui["scale"])
            == (geo.width, geo.height),
            "Viewport mismatch",
        )
        result.update(window=win.id, process=self.process.pid, origin=[geo.x, geo.y])
        return result

    def prepare(self, selection):
        with self.picker.open("x") as dest:
            dest.write(selection)

    def clear(self):
        self.picker.unlink(missing_ok=True)

    def recordings(self):
        files = []
        for path in sorted((self.home / "captures").glob("*.isds")):
            require(
                path.is_file() and not path.is_symlink() and path.stat().st_nlink == 1,
                "Unsafe recording",
            )
            if path.stat().st_size > 64 << 20:
                files.append(dict(error="OVERSIZED_CLIP"))
                continue
            data = path.read_bytes()
            try:
                details = verify_simulator(data)
            except ValueError:
                details = dict(error="UNSUPPORTED_OR_INVALID_CLIP")
            files.append(dict(sha256=hashlib.sha256(data).hexdigest(), **details))
        return files

    def execute(self, name, args, state, node):
        if name == "screenshot":
            return {"png": png(self.display.capture(self.window))}
        if name == "prepare_dialog":
            self.prepare(args["selection"])
        elif name == "diagnostics":
            fields = (
                Path(f"/proc/{self.process.pid}/stat")
                .read_text()
                .rsplit(")", 1)[-1]
                .split()
            )
            return {
                "recordings": self.recordings(),
                "sandboxProcess": isolated_web_process(self.process.pid),
                "rssBytes": int(fields[21]) * os.sysconf("SC_PAGE_SIZE"),
                "cpuSeconds": (int(fields[11]) + int(fields[12]))
                / os.sysconf("SC_CLK_TCK"),
            }
        elif name == "recover":
            require(self.recovery, "Recovery disabled")
            action = args["action"]
            if action == "crash":
                self.process.kill()
                self.process.wait(timeout=3)
                return {"failed": True}
            if action == "finalization":
                require(state["session"]["recording"], "Active recording required")
                captures = self.home / "captures"
                require(
                    any(p.stat().st_size > 0 for p in captures.glob(".isds-*.partial")),
                    "No staged samples",
                )
                self.send(action)
                import re

                name = self.line(2).decode()
                require(
                    re.fullmatch(r"capture-[0-9a-f]{16}-[0-9]+\.isds", name),
                    "Missing active destination",
                )
                # Occupy only the active writer's destination until hard-link publication fails.
                destination = captures / name
                destination.mkdir()
                try:
                    image = self.display.close(self.window, self.process, True)
                    self.send("verify_failure")
                    require(
                        self.line(3) == b"publication failed",
                        "Recording did not fail publication",
                    )
                finally:
                    destination.rmdir()
                time.sleep(0.5)
                self.display.focus(self.window)
                return {"png": png(image)}
            self.send(action)
            time.sleep(0.6)
        elif name == "cancel_close":
            require(state["session"]["owner"], "No owner prompt")
            image = self.display.close(self.window, self.process, True, True)
            time.sleep(0.2)
            self.display.focus(self.window)
            return {"png": png(image)}
        else:
            details = self.display.action(
                self.window, state["ui"], node, args, self.observe
            )
            time.sleep(0.12)
            return details
        return {}

    def stop(self):
        require(
            self.process is not None and self.process.poll() is None,
            "Desktop exited before normal shutdown",
        )
        last = self.observe()
        state = last["session"]
        image = self.display.close(
            self.window, self.process, state["owner"] or state["recording"]
        )
        require(self.process.wait(timeout=5) == 0, "Nonzero application exit")
        runtime = self.home / ".isds"
        require(
            not (runtime / "simulator").exists()
            and not list(runtime.glob("s" + "?" * 16)),
            "Endpoint still present",
        )
        lock = runtime / "simulator.lock"
        if lock.exists():
            with lock.open("rb") as stream:
                fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
                require(
                    os.fstat(stream.fileno()).st_ino == lock.lstat().st_ino,
                    "Lock changed",
                )
        return {
            "exit": 0,
            "retired": True,
            "lastText": last["ui"]["text"],
            **({"png": png(image)} if image else {}),
        }
