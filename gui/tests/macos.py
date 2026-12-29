"""Check a verified offline-test executable on macOS or an isolated Linux Xvfb."""
import hashlib
import os
from pathlib import Path
import resource
import shutil
import subprocess
import sys
import tempfile
import re
import threading


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


root = Path(sys.argv[1])
require(sys.platform in ("darwin","linux") and root == root.resolve() and
        root.name.startswith("isds-test-") and root.stat().st_uid == os.getuid() and
        root.stat().st_mode & 0o077 == 0 and (root / "isds-offline.fixture").is_file(),
        "private marked fixture root required")
exe = Path(sys.argv[2]).resolve(strict=True)
if sys.platform == "linux":
    require(os.environ.get("ISDS_PRIVATE_XVFB") == "1" and os.environ.get("DISPLAY","").startswith(":")
            and "DBUS_SESSION_BUS_ADDRESS" in os.environ, "private Xvfb and D-Bus required")
    require("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS" not in os.environ, "sandbox required")
image = exe.read_bytes()
for marker in [b"private offline home required", b"Device disabled in offline test build",
               b"stage: private offline home verified", b"ISDS_TEST_WINDOW"]:
    require(marker in image, "wrong executable; refusing launch")
print(exe, hashlib.sha256(image).hexdigest(), flush=True)


def drive_virtual_display(pipe, lines):
    for line in pipe:
        lines.append(line)
        match = re.match(r"stage: drag (\d+) (\d+) ", line)
        if match:
            x, y = map(int, match.groups())
            subprocess.run(["xdotool", "mousemove", str(x), str(y), "mousedown", "1",
                            "mousemove", str(x), str(y-20)], timeout=3, check=True)
        elif line.startswith("stage: release mouse "):
            subprocess.run(["xdotool", "mousemove_relative", "--", "0", "-30",
                            "mouseup", "1"], timeout=3, check=True)


def launch(capture=None, failure=False):
    home = Path(tempfile.mkdtemp(prefix="isds-test-", dir=root))
    (home / "isds-offline.fixture").touch()
    args = [exe]
    if capture:
        shutil.copyfile(capture, home / "fixture.isds")
        args.append("--offline")
    env = dict(os.environ, HOME=str(home), CFFIXED_USER_HOME=str(home),
               TMPDIR=str(home), ISDS_TEST_WINDOW="1")
    if failure:
        env["ISDS_TEST_FAILURE"] = "1"
    if sys.platform == "linux":
        for key in ["XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_CACHE_HOME","XDG_RUNTIME_DIR"]:
            directory = home / key
            directory.mkdir(mode=0o700)
            env[key] = str(directory)
    print(home.name, args[1:], flush=True)
    with subprocess.Popen(args, cwd=home, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as process:
        if sys.platform == "linux":
            lines = []
            reader = threading.Thread(target=drive_virtual_display, args=(process.stdout,lines),daemon=True)
            reader.start()
            try:
                process.wait(timeout=75)
            except subprocess.TimeoutExpired:
                process.kill()
                print("".join(lines),flush=True)
                raise
            reader.join(timeout=3)
            log = "".join(lines)
        else:
            try:
                log, _ = process.communicate(timeout=75 if "ISDS_TEST_MEASURE" in env else 55)
            except subprocess.TimeoutExpired:
                process.kill()
                print(process.communicate()[0], flush=True)
                raise
    print(log, flush=True)
    require(process.returncode == 0 and "stage: failed" not in log and
            "stage: window error" not in log and "stage: rejected" not in log and
            "stage: shutdown complete" in log, "native check failed")
    if failure:
        for marker in ["shutdown failed reload=true", "stage: error visible",
                       "stage: restart after fault", "stage: peer on quit",
                       "stage: application ExitRequested"]:
            require(marker in log, marker)
        require(len(list((home / "captures").glob("*.isds"))) == 1, "quit did not save")
    elif capture:
        require("stage: quit factory=0 discovery=0" in log and
                not (home / ".isds").exists(), "unexpected live startup")
    else:
        if sys.platform == "linux":
            require("stage: release mouse " in log, "virtual pointer test missing")
        for marker in ["stage: confirm=false", "stage: confirm=true", "stage: spectrum",
                       "stage: window CloseRequested", "stage: record before exit",
                       "stage: retained recording and AI", "stage: reclaimed"]:
            require(marker in log, marker)
        files = sorted((home / "captures").glob("*.isds"))
        require(len(files) == 2, "missing completed recordings")
        return files[-1]


launch(launch())
launch(failure=True)
print("max child RSS bytes", resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss *
      (1024 if sys.platform == "linux" else 1))
