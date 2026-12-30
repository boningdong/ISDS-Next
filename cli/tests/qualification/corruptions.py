"""Challenge the validator with altered successful evidence from this run."""

import copy
import hashlib
import json
import struct
import tempfile
import zlib
from pathlib import Path
from types import SimpleNamespace

from inventory import inspect_exit
from oracle import output, recording, require, screen, transaction
from validator import private_id


def rejects(check, *args):
    try:
        check(*args)
    except (ValueError, IndexError):
        return
    raise AssertionError(f"accepted mutation: {check.__name__}")


def check_overflow(trace, failed_release):
    rows = trace["rows"]
    require(trace["truncated"] and len(rows) <= 1024, "overflow not latched")
    require(bool(trace["error"]) == failed_release, "transport result lost")
    if failed_release:
        require("release interface" in trace["error"], "missing release cause")
    events = [row.split(" ", 1)[1] for row in rows]
    cursor = 0
    for channel in (2, 1):
        cursor = events.index(f"attempt CH{channel} off: 1", cursor)
        reply = events.index(
            f"CH{channel} off expected=[02, 0{channel}, 10] length=4 matched status=01 ordinary", cursor
        )
        fields = events[reply - 1].split()
        require(
            fields[:4] == ["transfer", f"Stop{channel}", "Read", "0"]
            and 1000000 <= int(fields[4]) <= (1250000000 if channel == 2 else 2000000000)
            and fields[5:] == ["Complete(4)"],
            "lost final transfer",
        )
        cursor = events.index(f"CH{channel} off: 1", reply)
    outcome = "release failed: 0" if failed_release else "released interface: 0"
    require(
        events[cursor + 1 :] == ["release attempt: 0", outcome, "fixture drop", "port dropped"],
        "release and drop chronology",
    )


def messages(directory, phase):
    for item in sorted(directory.glob("[0-9][0-9].json")):
        obj = json.loads(item.read_bytes())
        if obj["key"][6] == phase:
            yield obj


def challenge_links(directory, blob, altered, session, originals):
    """Exercise the post-exit reader with private two-name copies and no child log."""
    for fault, reason in (
        ("content", "v1 content"),
        ("digest", "committed digest mismatch"),
        ("mode", "unsafe destination metadata"),
        ("alias", "unexpected alias"),
        ("foreign", "untrusted destination identity"),
        ("symlink", "unsafe evidence metadata"),
        ("success", "successful exit with retained staging"),
    ):
        evidence = directory / f"reject-{fault}"
        evidence.mkdir()
        with tempfile.TemporaryDirectory() as home:
            work = Path(home)
            stage, dest = work / "test.partial", work / "fresh.isds"
            stage.write_bytes(blob)
            validator = SimpleNamespace(
                directory=evidence,
                staging=list(private_id(stage.lstat())),
                staging_name=stage.name,
                digest=hashlib.sha256(blob).hexdigest(),
                session=session,
                originals=originals,
                sentinel=None,
            )
            if fault == "foreign":
                dest.write_bytes(blob)
            elif fault == "symlink":
                dest.symlink_to(stage)
            else:
                dest.hardlink_to(stage)
            if fault == "content":
                dest.write_bytes(altered)
            elif fault == "digest":
                validator.digest = "0" * 64
            elif fault == "mode":
                dest.chmod(0o400)
            elif fault == "alias":
                stage.rename(work / "other.partial")
            rejects(inspect_exit, work, validator, 0 if fault == "success" else 1)
            facts = json.loads((evidence / "inventory.json").read_bytes())
            require(facts["verification_error"] == reason, "wrong readback denial")
            saved = evidence / "committed"
            if fault in ("content", "digest", "success"):
                require(
                    saved.read_bytes() == dest.read_bytes() and facts["residue"] == [stage.name],
                    "missing failed readback",
                )
                require(
                    facts["digest_match"] == (fault == "success")
                    and facts["frames_verified"] == (fault != "content"),
                    "lost content decision",
                )
            else:
                require(not saved.exists(), "unsafe readback")


def challenge(directory):
    record_dir = directory / "record"
    inputs = list(messages(record_dir, "transaction"))
    session = inputs[0]["key"][3]
    originals = [message["data"]["raw"] for message in inputs]
    trace = inputs[0]["data"]["trace"]
    for target in (
        "descriptor accepted",
        "matched status=01",
        "released interface",
        "port dropped",
        "CH2 off",
        "Samples",
        "Stop1",
    ):
        damaged = copy.deepcopy(trace)
        rows = damaged["rows"]
        rows.pop(next(i for i, row in enumerate(rows) if target in row))
        rejects(transaction, damaged, False)
    damaged = copy.deepcopy(trace)
    damaged["rows"][3:5] = reversed(damaged["rows"][3:5])
    rejects(transaction, damaged, False)
    rejects(transaction, dict(trace, truncated=True), False)
    rejects(transaction, dict(trace, rows=trace["rows"] * 2), False)

    for span, other, period, good in [
        (20, 5, 950, True),
        (20, 5, 1050, True),
        (19, 0, 1000, False),
        (20, 6, 1000, False),
        (20, 0, 949, False),
        (20, 0, 1051, False),
    ]:
        codes = bytes(
            x
            for i in range(16384)
            for x in (100 + span * (i % period >= period // 2), 120 + other * (i == 0))
        )
        if good:
            screen(codes)
        else:
            rejects(screen, codes)
    codes = bytes(originals[0]["codes"])
    rejects(screen, bytes([0]) + codes[1:])
    rejects(screen, bytes([255]) + codes[1:])
    rejects(screen, bytes(reversed(codes)))
    rejects(screen, codes[:-2])

    blob = (record_dir / "committed").read_bytes()
    rejects(recording, blob[:-1], session, originals)
    rejects(recording, blob, session + 1, originals)
    rejects(recording, blob, session, originals + [originals[-1]])
    offset = 10
    for expected in (1, 1, 2):
        tag, size = struct.unpack_from("<BI", blob, offset)
        end = offset + 5 + size
        require(
            tag == expected and zlib.crc32(blob[offset:end]) == struct.unpack_from("<I", blob, end)[0],
            "record framing",
        )
        if tag == 1:
            for position in (offset + 6, offset + 24, end - 1):
                altered = bytearray(blob)
                altered[position] ^= 1
                struct.pack_into("<I", altered, end, zlib.crc32(altered[offset:end]))
                rejects(recording, altered, session, originals)
                if position == end - 1 and offset == 10:
                    challenge_links(directory, blob, altered, session, originals)
        offset = end + 4
    require(offset == len(blob), "trailing data")
    measured = json.loads((directory / "measure/out").read_bytes())["result"]
    original = next(messages(directory / "measure", "transaction"))["data"]["raw"]
    sid = int(measured["capture_id"]["session"])
    for field in ("mean", "rms", "peak_to_peak"):
        wrong = copy.deepcopy(measured)
        wrong["measurement"]["statistics"][field] += 0.01
        rejects(output, wrong, sid, 1, original, 1)
    rejects(output, measured, sid, 2, original, 1)
    rejects(output, measured, sid, 1, original, 2)
    rejects(output, dict(measured, within="continuous"), sid, 1, original, 1)
