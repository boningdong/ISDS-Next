"""Run destructive capability probes in children: failed WebKit startup may abort."""

import os
import subprocess
import sys
import time
from pathlib import Path


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def isolated_web_process(pid):
    # A sandbox flag is insufficient: the process must exist in nested namespaces.
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            if not (proc / "comm").read_text().startswith("WebKitWeb"):
                continue
            status = (proc / "status").read_text().splitlines()
            if not {"NoNewPrivs:\t1", "Seccomp:\t2"}.issubset(status):
                continue
            if not all(
                (proc / "ns" / ns).stat().st_ino
                != Path(f"/proc/{pid}/ns/{ns}").stat().st_ino
                for ns in ("mnt", "pid")
            ):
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
    raise RuntimeError("No verified isolated WebKit child")


def webkit():
    import gi

    gi.require_version("WebKit2", "4.1")
    gi.require_version("Gtk", "3.0")
    from gi.repository import WebKit2, Gtk, GLib

    context = WebKit2.WebContext.get_default()
    require(context.get_sandbox_enabled(), "Sandbox disabled")
    view = WebKit2.WebView.new_with_context(context)
    window = Gtk.Window()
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
                print(isolated_web_process(os.getpid()))
                return
        time.sleep(0.005)
    raise RuntimeError("No sandboxed render")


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
    require(
        os.getuid() != 0 and os.environ.get("WEBKIT_FORCE_SANDBOX") == "1",
        "Untrusted profile",
    )
    require(not any("DISABLE_SANDBOX" in key for key in os.environ), "Sandbox override")
    checks = {
        "payload": ["sha256sum", "--quiet", "-c", "/proof/payload.sha256"],
        "namespace": ["unshare", "-Ur", "true"],
        "bubblewrap": ["bwrap", "--unshare-user", "--ro-bind", "/", "/", "true"],
        "proxy": ["xdg-dbus-proxy", "--version"],
        "fonts": ["fc-match", "sans"],
        "accessibility": [sys.executable, "-B", "-m", __spec__.name, "dialog"],
        "webkit": [sys.executable, "-B", "-m", __spec__.name, "webkit"],
    }
    results = {}
    for name, cmd in checks.items():
        try:
            result = subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                cwd="/" if name == "payload" else None,
                timeout=10,
            )
            results[name] = (
                "ok"
                if not result.returncode
                else (
                    f"exit {result.returncode}: "
                    + result.stderr.decode(errors="replace")[-384:]
                )
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            results[name] = type(exc).__name__
    return results


def ready(results):
    return set(results) == {
        "payload",
        "namespace",
        "bubblewrap",
        "proxy",
        "fonts",
        "accessibility",
        "webkit",
    } and set(results.values()) == {"ok"}


if __name__ == "__main__":
    {"webkit": webkit, "dialog": dialog}[sys.argv[1]]()
