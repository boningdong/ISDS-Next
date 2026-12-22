"""Build and exercise the scripted executable in isolated homes on macOS."""

import contextlib
import fcntl
import hashlib
import json
import os
import resource
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from corruptions import challenge, check_overflow
from decisions import check_decisions
from inventory import SENTINEL, check_cleanup, inspect_exit
from oracle import output, recording, require
from validator import Evidence, Validator, identity, now, store

ROOT = Path(__file__).resolve().parents[3]
MARKER = "isds-scripted-v1"
PRESET = "--rate 1000000 --samples 16384"
ARGS = {
    "identify": "",
    "capture": PRESET,
    "measure": PRESET + " --channel 1",
    "record": PRESET + " --frames 2 --output fresh.isds",
}


def build(folder, fixture):
    target = folder / ("fixture" if fixture else "ordinary")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_NET_OFFLINE="true")
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    env["RUSTFLAGS"] = "--cfg isds_qualification --cfg isds_offline_fixture" if fixture else ""
    with (folder / (target.name + ".log")).open("xb") as log:
        subprocess.run(
            [
                "cargo",
                "build",
                "-vv",
                "--offline",
                "--locked",
                "--release",
                "-p",
                "isds",
                "--bin",
                "isds",
            ],
            cwd=ROOT,
            env=env,
            stdout=log,
            stderr=log,
            check=True,
        )
    exe = target / "release/isds"
    data = exe.read_bytes()
    require((MARKER.encode() in data) == fixture and b"isds-guarded-v1" not in data, "build marker")
    if fixture:
        symbols = subprocess.check_output(["nm", "-u", exe])
        require(
            b"libusb_get_device_list" not in symbols and b"libusb_open" not in symbols,
            "USB-capable executable",
        )
    return exe, hashlib.sha256(data).hexdigest()


def transfers(case):
    descriptor = bytearray(299)
    descriptor[0] = 8
    descriptor[17:30] = b"ISDS205C(1.1)"
    descriptor[41:62] = struct.pack(">B5I", 5, 1000000, 4000000, 8000000, 16000000, 48000000)
    descriptor[72:77] = bytes.fromhex("020109052e")
    descriptor[79] = 4
    for i in range(8):
        descriptor[81 + i * 10] = 110 + i // 2
    replies = [bytes.fromhex("ffffffffff1122334455"), bytes(5)]
    replies += (
        [descriptor] if case == "single" else [descriptor[:192], descriptor[192:256], descriptor[256:]]
    )
    replies.append(b"\xaa")
    for header in [
        "02ff12",
        "020101",
        "020201",
        "02ff08",
        "020106",
        "020206",
        "020104",
        "020204",
        "020119",
        "020219",
    ]:
        if header == "02ff08" and case == "heartbeat":
            replies.append(bytes.fromhex("00fffe10"))
        replies.append(bytes.fromhex(header + ("00" if case == "ack" else "01")))
    samples = bytearray(36864)
    for i in range(16384):
        samples[2056 + 2 * i] = 100 if i % 1000 < 500 else 140
        samples[2057 + 2 * i] = 120 + (4 if case == "bad-ch2" and i % 1000 >= 500 else 0)
    replies.append(samples)
    for channel in (2, 1):
        if case.startswith("cleanup-overflow") and (channel == 2 or case.endswith("release")):
            replies.extend([bytes.fromhex("00fffe10")] * 140)
        replies.append(bytes([2, channel, 16, 1]))
    return b"".join(struct.pack(">H", len(r)) + r for r in replies)


def envelope(data, command):
    value = json.loads(data)
    require(
        data.endswith(b"\n")
        and data.count(b"\n") == 1
        and value["ok"] is True
        and value["version"] == 1
        and value["command"] == command
        and set(value) == {"ok", "version", "command", "source", "result"},
        "envelope",
    )
    return value["result"]


def replay(exe, work, validator):
    original = (work / "fresh.isds").read_bytes()
    recording(original, validator.session, validator.originals)
    for n in (2, 1):
        for channel in (None, 1, 2):
            args = [exe, "replay", "--input", "fresh.isds", "--frame", str(n), "--json"]
            if channel:
                args += ["--measure", "--channel", str(channel)]
            p = subprocess.run(args, cwd=work, env={"HOME": str(work)}, capture_output=True, check=True)
            require(not p.stderr and original == (work / "fresh.isds").read_bytes(), "offline replay")
            output(
                envelope(p.stdout, "replay"),
                validator.session,
                n,
                validator.originals[n - 1],
                channel,
                True,
            )


def lock(file, held):
    try:
        fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        require(held, "leaked lock")
    else:
        require(not held, "lost ownership")
        fcntl.flock(file, fcntl.LOCK_UN)


def barrier(work, child, sock, probe, action, directory):
    point = (work / "paused").read_text()
    if action.startswith("damage:"):
        _, name, fault = action.split(":")
        target = directory / name
        if fault == "mode":
            target.chmod(0o400)
        elif fault == "truncate":
            os.truncate(target, 0)
        elif fault == "malformed":
            with target.open("ab") as stream:
                stream.write(b"bad row\n")
        else:
            saved = target.rename(directory / "displaced")
            if fault == "replace":
                target.write_bytes(saved.read_bytes())
    elif action in ("busy", "ready"):
        fcntl.flock(probe, fcntl.LOCK_EX | fcntl.LOCK_NB)
    elif action == "signal":
        child.send_signal(signal.SIGINT)
    elif action == "close":
        sock.close()
    elif action == "peer":
        with socket.socket(socket.AF_UNIX) as peer:
            peer.settimeout(1)
            peer.connect(str(next((work / ".isds").glob("d????????????????"))))
            try:
                require(peer.recv(1) == b"", "foreign read")
            except ConnectionResetError:
                pass
    elif action == "sentinel":
        (work / "fresh.isds").write_bytes(b"keep")
        sentinel = identity(work / "fresh.isds")
        (work / "continue").touch()
        return sentinel
    elif action == "substitute":
        stage = next(work.glob("*.partial"))
        stage.rename(work / "original")
        stage.write_bytes(SENTINEL)
    elif action == "timeout":
        time.sleep(5.1)
    elif action == "delay":
        time.sleep(0.1)
    elif action == "overdue":
        time.sleep(0.65)
    elif action == "distinct":
        script = work / "transfers"
        data = bytearray(script.read_bytes())
        offset = data.index(bytes.fromhex("9000") + bytes(2056)) + 2058
        for i in range(16384):
            data[offset + 2 * i] += 7
            data[offset + 2 * i + 1] += 3
        script.write_bytes(data)
    elif action == "hold":
        lock(probe, True)
    elif action == "released":
        lock(probe, False)
    elif action == "retire":
        lock(probe, True)
        (work / ".isds/device").write_bytes(b"conflicting")
    elif action == "replace-lock":
        (work / ".isds.lock").rename(work / "preflight-lock")
        (work / ".isds.lock").touch()
    elif action == "tamper":
        target = next(work.glob("*.partial"))
        with target.open("r+b") as file:
            file.seek(200)
            file.write(b"\x00")
    elif action == "unlink":
        next(work.glob("*.partial")).unlink()
    elif action == "retain":
        require(point == "linked", "early unlink denial")
        # Wake the child from outside the now read-only fixture directory.
        marker = directory.resolve() / "marker"
        (work / "continue").symlink_to(marker)
        work.chmod(0o500)
        marker.touch()
        return
    elif action == "late":
        time.sleep(0.28)
    else:
        raise ValueError(point)
    (work / "continue").touch()


def supervise(child, sock, validator, work, case, action, probe):
    previous = None
    pending = bytearray()
    sock.settimeout(0.01)
    while True:
        if action and (work / "paused").exists() and (work / "paused").stat().st_size:
            validator.sentinel = barrier(work, child, sock, probe, action, validator.directory)
            action = None
            if sock.fileno() < 0:
                return
        validator.check()
        try:
            chunk = sock.recv(65536)
        except TimeoutError:
            continue
        if not chunk:
            validator.check(complete=True)
            require(not pending and not action, "missing barrier or partial request")
            return
        pending.extend(chunk)
        if len(pending) < 4:
            continue
        size = int.from_bytes(pending[:4], "big")
        require(0 < size <= 1 << 20 and len(pending) <= size + 4, "framing")
        if len(pending) < size + 4:
            continue
        body = bytes(pending[4:])
        pending.clear()
        phase = json.loads(body)["key"][6]
        if case == "missing-verdict" and phase == "transaction":
            return
        if case == "changed" and phase == "original":
            (validator.directory / "00.json").write_bytes(b"changed")
        if case == "sink" and phase == "transaction":
            (validator.directory / f"{validator.index:02}.json").touch()
        reply = validator.accept(body)
        if phase == "source":
            if case == "partial":
                sock.sendall(b"\x00\x00\x00")
                return
            if case == "spent" and validator.number == 2:
                reply = previous
            if case == "stall":
                time.sleep(0.3)
                return
            if case == "wrong":
                reply = b"[]"
        if phase == "source":
            previous = reply
        if phase == "transaction" and case == "negative":
            reply = b"[]"
        packet = len(reply).to_bytes(4, "big") + reply
        sock.sendall(packet * (2 if phase == "source" and case == "duplicate" else 1))
        if phase == "source" and case == "queued":
            sock.close()
            return


def exercise(
    directory,
    binary,
    ordinary,
    command,
    case="ok",
    *,
    pause="",
    action="",
    clock="",
    age=0,
    success=False,
    commits=False,
    entries=None,
    expected=None,
):
    exe, digest = binary
    require(hashlib.sha256(exe.read_bytes()).hexdigest() == digest, "fixture changed")
    directory.mkdir()
    parent, child = socket.socketpair()
    with (
        tempfile.TemporaryDirectory(dir="/private/tmp") as home,
        parent,
        child,
        contextlib.ExitStack() as stack,
    ):
        work = Path(home)
        if action == "retain":
            stack.callback(work.chmod, 0o700)
        (work / "transfers").write_bytes(transfers(case))
        path = work / ".isds.lock"
        path.touch()
        if case == "stale":
            (work / ".isds").mkdir()
            (work / ".isds/device").write_bytes(b"ambiguous")
        if action == "ready":
            (work / ".isds").mkdir()
            endpoint = work / ".isds/d0000000000000001"
            listener = stack.enter_context(socket.socket(socket.AF_UNIX))
            listener.bind(str(endpoint))
            endpoint.chmod(0o600)
            listener.listen(1)
            listener.setblocking(False)
            m = endpoint.lstat()
            discovery = {
                "format": "isds-session-v1",
                "source": "device",
                "instance": 1,
                "socket": {"dev": m.st_dev, "ino": m.st_ino},
            }
            (work / ".isds/device").write_text(json.dumps(discovery))
        with (
            path.open("r+b") as probe,
            (directory / "events").open("xb") as diag,
            (directory / "out").open("xb") as out,
            (directory / "err").open("xb") as err,
        ):
            evidence = Evidence((diag, out, err))
            lock(probe, False)
            launch = now()
            env = {
                "HOME": home,
                "ISDS_CASE": case,
                "ISDS_PAUSE": pause,
                "ISDS_CLOCK": clock,
                "ISDS_AGE": str(age),
                "ISDS_USB_TRACE": "1",
                "ISDS_START_NS": str(launch),
                "ISDS_CONTROL_FD": str(child.fileno()),
                "ISDS_DIAGNOSTIC_FD": str(diag.fileno()),
            }
            args = [exe, command, *ARGS[command].split(), "--json"]
            start_cpu = time.process_time_ns()
            reader, writer = os.pipe()
            os.close(reader)
            with os.fdopen(writer, "wb") as broken, (work / "transfers").open("rb") as readonly:
                output_file = {"report": broken, "absent": readonly}.get(case, out)
                p = subprocess.Popen(
                    args,
                    cwd=home,
                    env=env,
                    pass_fds=(child.fileno(), diag.fileno()),
                    stdin=subprocess.DEVNULL,
                    stdout=output_file,
                    stderr=err,
                )
            child.close()
            diag.close()
            require(not parent.get_inheritable() and child.fileno() == -1, "leaked endpoint")
            validator = Validator(
                directory, p.pid, command, launch, identity(path), MARKER, evidence, work
            )
            refusal = None
            try:
                supervise(p, parent, validator, work, case, action, probe)
            except (OSError, ValueError, IndexError) as e:
                refusal = str(e)
            finally:
                parent.close()
            _, status, usage = os.wait4(p.pid, 0)
            p.returncode = os.waitstatus_to_exitcode(status)
            if action == "retain":
                work.chmod(0o700)
            wall = now() - launch
            cpu = time.process_time_ns() - start_cpu
            inventory = inspect_exit(work, validator, p.returncode)
            lock(probe, False)
        try:
            evidence.verify(complete=True)
        except (ValueError, OSError) as error:
            if not action.startswith("damage:") and case != "changed":
                raise
            require(refusal and p.returncode != 0, "undetected loss")
            require(not action or (work / "continue").exists(), "missing barrier")
            require(
                inventory["callbacks"] == inventory["opens"] == entries
                and inventory["committed"] == commits,
                "admission after loss",
            )
            require(not inventory["residue"] and not list(work.glob("*.partial")), "cleanup after loss")
            facts = {
                **inventory,
                "command": command,
                "case": case,
                "action": action,
                "pause": pause,
                "entries": entries,
                "refusal": refusal,
                "evidence_error": str(error),
                "link_result": "unknown",
                "steps": validator.index,
            }
            store(directory / "result.json", json.dumps(facts).encode())
            print(directory.name, p.returncode, inventory["opens"], refusal, flush=True)
            return
        require(not action.startswith("damage:"), "undetected evidence damage")
        rows = [json.loads(line) for line in (directory / "events").read_bytes().splitlines()]
        if action == "ready":
            try:
                other, _ = listener.accept()
            except BlockingIOError:
                pass
            else:
                other.close()
                raise AssertionError("connected to another owner")
            require(json.loads((work / ".isds/device").read_text()) == discovery, "changed owner record")
        events = [e for _, e in rows]
        cause = check_decisions(events, p.returncode, expected, clock, age)
        if action:
            require((work / "continue").exists(), "missed barrier")
        if action == "peer" or case == "duplicate-peer":
            require("peer rejected" in events, "interference not latched")
        traces = [e for e in events if isinstance(e, dict) and "rows" in e]
        opens, appends, measured = inventory["opens"], inventory["appends"], inventory["measured"]
        require(opens == len(traces), "lost device evidence")
        if case.startswith("cleanup-overflow") or case == "overflow":
            check_overflow(traces[0], case.endswith("release"))
            require(not appends and refusal == "incomplete", "overflow accepted")
        ledger = next(e["end"] for e in events if isinstance(e, dict) and "end" in e)
        require(
            ledger["charged"] == ledger["suppressed"] + ledger["success"] + ledger["failure"]
            and opens == ledger["dispatched"]
            and ledger["success"] + ledger["failure"] == opens,
            "transaction accounting",
        )
        if command == "record" and case != "worker-panic":
            require(
                events.count("source callback") == inventory["callbacks"] == ledger["charged"],
                "source entries",
            )
        if clock:
            require(measured == (clock == "measure" and age < 250000000), "measurement calls")
            require(
                appends == (2 if clock == "link" or success and command == "record" else 0),
                "append calls",
            )
            if clock == "dispatch" and not success:
                require(ledger["suppressed"] == 1, "dispatch refunded")
        if case == "timeout-release":
            error = json.loads((directory / "out").read_bytes())["error"]
            require(
                error["code"] == "timeout" and error["cleanup"][-1]["phases"] == ["release interface"],
                "dropped nested failure",
            )
        if case == "report":
            require(
                p.returncode == 4 and b"output_failed" in (directory / "err").read_bytes(),
                "report error",
            )
        committed = inventory["committed"]
        facts = {
            **inventory,
            "first_cause": cause,
            "command": command,
            "case": case,
            "pause": pause,
            "action": action,
            "clock": clock,
            "age": age,
            "refusal": refusal,
            "steps": validator.index,
            "entries": len(traces),
            "ledger": ledger,
            "wall_ns": wall,
            "cpu_s": usage.ru_utime + usage.ru_stime,
            "rss": usage.ru_maxrss,
            "parent_ns": cpu,
            "parent_peak": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
            "evidence": sum(x.stat().st_size for x in directory.iterdir()),
        }
        check_cleanup(work, facts, action, events, directory)
        if action == "retain":
            replay(ordinary, work, validator)
        if action == "sentinel":
            require((work / "fresh.isds").read_bytes() == b"keep", "replaced destination")
        if case == "stale":
            require((work / ".isds/device").read_bytes() == b"ambiguous", "recovered stale discovery")
        print(directory.name, p.returncode, len(traces), refusal, flush=True)
        require(committed == (commits or success and command == "record"), "publication")
        require((p.returncode == 0) == success and wall < 30 * 10**9, "exit")
        require(len(traces) <= (2 if command == "record" else 1), "tail")
        if entries is not None:
            require(len(traces) == entries, "unexpected transaction count")
        if success:
            require(not refusal and validator.index == len(validator.steps), "missing verdict")
            require(not (directory / "err").read_bytes(), "unexpected diagnostics")
            require(not list((work / ".isds").iterdir()), "runtime residue")
            require("reserved" in events and "released" in events, "reservation chronology")
            recordings = [p.name for p in work.glob("*.isds") if p.is_file()]
            require(recordings == (["fresh.isds"] if command == "record" else []), "implicit file")
            if command == "record":
                times = {str(e): t for t, e in rows}
                facts["shutdown_ns"] = times["joined"] - times["{'append': 2}"]
                facts["shutdown_pass"] = 0 <= facts["shutdown_ns"] < 500000000
                require(facts["shutdown_pass"] == (action != "overdue"), "shutdown threshold")
                if action == "distinct":
                    for n, raw in enumerate(validator.originals):
                        require(
                            raw["codes"]
                            == [
                                code
                                for i in range(16384)
                                for code in ((100 if i % 1000 < 500 else 140) + 7 * n, 120 + 3 * n)
                            ],
                            "changed source sequence",
                        )
                replay(ordinary, work, validator)
        store(directory / "result.json", json.dumps(facts).encode())


def main():
    os.umask(0o077)
    require(sys.platform == "darwin" and os.geteuid() != 0, "ordinary macOS user required")
    directory = Path(sys.argv[1]).resolve()
    directory.mkdir()
    with tempfile.TemporaryDirectory() as build_root:
        folder = Path(build_root)
        binary = build(folder, True)
        ordinary, ordinary_hash = build(folder, False)
        store(
            directory / "builds.json",
            json.dumps({"scripted": binary[1], "ordinary": ordinary_hash}).encode(),
        )
        for path in folder.glob("*.log"):
            store(directory / path.name, path.read_bytes())
        suite(directory, binary, ordinary)


def suite(directory, binary, ordinary):
    def run(label, command="record", **options):
        exercise(directory / label, binary, ordinary, command, **options)

    for command in ARGS:
        run(command, command, success=True)
        run(command + "-busy", command, pause="election", action="busy", entries=0)
        run(command + "-ready", command, pause="election", action="ready", entries=0)
    challenge(directory)
    run("wrong-lock", pause="election", action="replace-lock", entries=0)
    run("spent-permission", case="spent", entries=1, expected=("source", ["invalid reply"]))
    run("wrong", case="wrong", entries=0, expected=("source", ["invalid reply"]))
    run("duplicate", case="duplicate", entries=0, expected=("source", ["unexpected bytes"]))
    run("stall", case="stall", entries=0, expected=("source", ["expired"]))
    run("early-release", case="publish", pause="released", action="released", entries=0)
    for command in ("record", "identify"):
        run(
            f"stale-{command}",
            command,
            case="stale",
            pause="released",
            action="released",
            entries=0,
            expected=("session", ["unexpected discovery"]),
        )
    run("partial-control", case="partial", entries=0, expected=("source", ["EOF"]))
    run("queued", case="queued", entries=0, expected=("source", ["hangup", "EOF"]))
    run("negative", case="negative", entries=1, expected=("transaction", ["invalid reply"]))
    run("altered", case="altered", entries=1, expected=("append", ["original mismatch"]))
    for case in (
        "server",
        "join",
        "publish",
        "credentials",
        "inspect",
        "stale",
        "duplicate-peer",
        "server-panic",
        "worker-panic",
        "disconnect",
    ):
        run(case, case=case, entries=0)
    for case in (
        "single",
        "ack",
        "bad-ch2",
        "claim",
        "release",
        "timeout-release",
        "missing",
        "short",
        "sink",
        "write",
        "overflow",
        "cleanup-overflow",
        "cleanup-overflow-release",
        "missing-verdict",
        "changed",
    ):
        run(case, case=case, entries=1)
    run("heartbeat", case="heartbeat", success=True, entries=2)
    for phase in ("charge", "dispatch", "measure", "append", "link"):
        for delta in (-1, 0, 1):
            command = "measure" if phase == "measure" else "record"
            count = {"charge": 0, "dispatch": 0, "measure": 1, "append": 1, "link": 2}[phase]
            run(
                f"{phase}-{delta}",
                command,
                clock=phase,
                age=250000000 + delta,
                success=delta < 0,
                entries=(1 if command == "measure" else 2) if delta < 0 else count,
            )
    for point in ("bound", "joined local"):
        run("foreign-" + point, pause=point, action="peer", entries=0)
    run("peer-at-admission", pause="reply", action="peer", entries=0)
    run(
        "lost-after-charge",
        pause="source callback",
        action="close",
        entries=0,
        expected=("dispatch", ["EOF", "hangup"]),
    )
    run("lost-during-append", pause="append1", action="close", entries=1)
    for point in ("reply", "charge", "source callback", "dispatch"):
        phase = "ready" if point in ("reply", "charge") else "charged"
        run("interrupt-" + point, pause=point, action="signal", entries=0, expected=(phase, ["SIGINT"]))
    for point in ("link", "authorized", "linked"):
        for action in ("signal", "close"):
            run(point + "-" + action, pause=point, action=action, commits=point != "link", entries=2)
    run("hold-startup", case="publish", pause="startup retire", action="hold", entries=0)
    run("hold-stop", pause="stop", action="hold", success=True, entries=2)
    run("hold-join", pause="joined", action="hold", success=True, entries=2)
    run("retirement", pause="joined", action="retire", entries=2, expected=("session", ["retire error"]))
    run(
        "late-callback",
        pause="source callback",
        action="late",
        entries=0,
        expected=("dispatch", ["expired"]),
    )
    run("read-fault", case="reader")
    run("sync-fault", case="sync", entries=2)
    run("unlink-fault", pause="linked", action="unlink", commits=True, entries=2)
    run("unlink-report", case="report", pause="linked", action="unlink", commits=True, entries=2)
    for label, case in (("retained", "ok"), ("retained-report", "report")):
        run(
            label,
            case=case,
            pause="linked",
            action="retain",
            commits=True,
            entries=2,
            expected=("session", ["staging cleanup unresolved"]),
        )
    run("retained-recovery", success=True, entries=2)
    run("report-fault", case="report", commits=True, entries=2)
    run("absent-report", case="absent", commits=True, entries=2)
    run("lost-during-sync", pause="synced", action="close", entries=2)
    run(
        "replace",
        pause="closed",
        action="substitute",
        entries=2,
        expected=("staged", ["identity changed"]),
    )
    run("replace-abort", case="write", pause="append1", action="substitute", entries=1)
    run("replace-drop", case="drop", pause="before drop", action="substitute", entries=0)
    for name in ("events", "05.json", "out", "err"):
        for fault in ("missing", "replace", "mode", "truncate"):
            if fault == "truncate" and name in ("out", "err"):
                continue
            run(f"{name}-{fault}", pause="append1", action=f"damage:{name}:{fault}", entries=1)
    run("malformed", pause="append1", action="damage:events:malformed", entries=1)
    run("lost-after-link", pause="linked", action="damage:events:missing", entries=2, commits=True)
    run("tamper", pause="closed", action="tamper", entries=2)
    run("compete", pause="authorized", action="sentinel", entries=2)
    run("timeout", pause="append1", action="timeout", entries=1)
    run("overdue", pause="stop", action="overdue", entries=2, success=True)
    run("distinct", pause="append1", action="distinct", entries=2, success=True)
    for point in ("bound", "append2", "after append", "stop"):
        run("slow-" + point, pause=point, action="delay", entries=2, success=True)
    for i in range(5):
        for case in ("ok", "delay"):
            run(f"{case}-{i}", case=case, entries=2, success=True)


if __name__ == "__main__":
    main()
