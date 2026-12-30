"""Run destructive capability probes in children: failed WebKit startup may abort."""

import os
import json
import re
import subprocess
import sys
import time
from pathlib import Path


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def defaults(env):
    return not any(
        "SANDBOX" in key or key.startswith(("ISDS_", "LD_PRELOAD", "WEBKIT_INSPECTOR"))
        for key in env
    )


def boundary():
    require(
        os.geteuid() == os.getegid() == 10001 and defaults(os.environ),
        "Unexpected guest identity or overrides",
    )
    status = dict(
        line.split(":", 1)
        for line in Path("/proc/self/status").read_text().splitlines()
    )
    require(
        int(status["NoNewPrivs"]) == 1
        and int(status["Seccomp"]) == 2
        and all(
            int(status[k], 16) == 0 for k in ("CapEff", "CapPrm", "CapBnd", "CapAmb")
        ),
        "Guest privilege check failed",
    )
    require(
        not Path("/dev/bus/usb").exists() and not Path("/var/run/docker.sock").exists(),
        "Unexpected guest device or socket",
    )
    require(
        re.fullmatch(r":[0-9]+", os.environ["DISPLAY"])
        and Path(os.environ["XAUTHORITY"]).is_file()
        and os.environ["DBUS_SESSION_BUS_ADDRESS"].startswith("unix:"),
        "Private display or bus missing",
    )
    return {
        name: os.readlink("/proc/self/ns/" + name)
        for name in ("pid", "ipc", "net", "mnt")
    }


def web_process(pid):
    # Require an owned WebKit child under Docker's restrictions, regardless of
    # whether the default WebContext also uses a nested sandbox.
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            if not (proc / "comm").read_text().startswith("WebKitWeb"):
                continue
            status = (proc / "status").read_text().splitlines()
            if not {"NoNewPrivs:\t1", "Seccomp:\t2"}.issubset(status):
                continue
            parent = proc
            while parent.name != "1":
                if parent.name == str(pid):
                    return int(proc.name)
                parent = Path("/proc") / next(
                    line.split()[1]
                    for line in (parent / "status").read_text().splitlines()
                    if line.startswith("PPid:")
                )
        except (OSError, StopIteration):
            continue
    raise RuntimeError("No verified WebKit child of the expected process")


def webkit():
    import gi

    gi.require_version("WebKit2", "4.1")
    gi.require_version("Gtk", "3.0")
    from gi.repository import WebKit2, Gtk, GLib

    context = WebKit2.WebContext.get_default()
    report = dict(
        source="probe",
        pid=os.getpid(),
        version=".".join(
            str(v())
            for v in (
                WebKit2.get_major_version,
                WebKit2.get_minor_version,
                WebKit2.get_micro_version,
            )
        ),
    )
    try:
        report["sandbox"] = "enabled" if context.get_sandbox_enabled() else "disabled"
    except (AttributeError, GLib.Error) as exc:
        report.update(sandbox="unknown", reason=type(exc).__name__)
    view = WebKit2.WebView.new_with_context(context)
    window = Gtk.Window()
    window.set_default_size(320, 240)
    window.move(0, 0)
    window.add(view)
    window.show_all()
    view.load_html(
        "<title>local</title><body style='background:#18ba71'>safe</body>", None
    )
    until = time.monotonic() + 6
    while time.monotonic() < until:
        GLib.MainContext.default().iteration(False)
        if view.get_title() == "local":
            from PIL import ImageGrab

            if ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).getpixel((100, 100))[
                :3
            ] == (24, 186, 113):
                report.update(child=web_process(os.getpid()), rendered=True)
                print(json.dumps(report))
                return
        time.sleep(0.005)
    raise RuntimeError("No local WebKit render: " + json.dumps(report))


def dialog():
    from ..native.modal import answer

    p = subprocess.Popen(
        [
            "zenity",
            "--question",
            "--no-markup",
            "--title=Probe",
            "--text=Private confirmation",
            "--ok-label=Ok",
            "--cancel-label=Cancel",
        ]
    )
    try:
        answer(p.pid, "Probe", "Private confirmation", "Cancel")
        require(p.wait(timeout=2) == 1, "Cancel failed")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


def probe():
    try:
        namespaces = boundary()
    except (RuntimeError, OSError, KeyError, ValueError) as exc:
        return {"boundary": str(exc)}
    checks = {
        "payload": ["sha256sum", "--quiet", "-c", "/proof/payload.sha256"],
        "fonts": ["fc-match", "sans"],
        "accessibility": [sys.executable, "-B", "-m", __spec__.name, "dialog"],
        "webkit": [sys.executable, "-B", "-m", __spec__.name, "webkit"],
    }
    results = {"boundary": "ok", "namespaces": namespaces}
    for name, cmd in checks.items():
        try:
            result = subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                cwd="/" if name == "payload" else None,
                timeout=10,
            )
            if name == "webkit" and not result.returncode:
                results[name] = json.loads(result.stdout)
                continue
            results[name] = (
                "ok"
                if not result.returncode
                else (
                    f"exit {result.returncode}: "
                    + result.stderr.decode(errors="replace")[-384:]
                )
            )
        except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
            results[name] = type(exc).__name__
    return results


def ready(results):
    report = results.get("webkit")
    ns = results.get("namespaces")
    return (
        all(
            results.get(key) == "ok"
            for key in ("boundary", "payload", "fonts", "accessibility")
        )
        and isinstance(ns, dict)
        and all(ns.get(k) for k in ("pid", "ipc", "net", "mnt"))
        and isinstance(report, dict)
        and report.get("source") == "probe"
        and report.get("rendered") is True
        and bool(report.get("child") and report.get("version") and report.get("pid"))
        and (
            report.get("sandbox") in ("enabled", "disabled")
            or (report.get("sandbox") == "unknown" and bool(report.get("reason")))
        )
    )


if __name__ == "__main__":
    {"webkit": webkit, "dialog": dialog}[sys.argv[1]]()
