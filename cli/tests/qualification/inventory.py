"""Reconcile the private fixture home before attempting to parse child diagnostics."""

import hashlib
import json
import os
import stat

from oracle import recording, require
from validator import private_id, store

SENTINEL = b"preserve this unrelated sentinel"


def read_destination(work, validator, facts):
    dest = work / "fresh.isds"
    names = [dest]
    if facts["residue"]:
        require(facts["residue"] == [validator.staging_name], "unexpected alias")
        names.append(work / validator.staging_name)

    def verify(m):
        require(
            [m.st_dev, m.st_ino] == validator.staging
            and stat.S_ISREG(m.st_mode)
            and m.st_uid == os.geteuid()
            and stat.S_IMODE(m.st_mode) == 0o600
            and m.st_nlink == len(names)
            and m.st_size <= 1 << 20,
            "unsafe destination metadata",
        )

    for path in names:
        verify(path.lstat())
    with os.fdopen(os.open(dest, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        verify(os.fstat(stream.fileno()))
        blob = stream.read((1 << 20) + 1)
        verify(os.fstat(stream.fileno()))
    for path in names:
        verify(path.lstat())
    store(validator.directory / "committed", blob)
    facts["sha256"] = hashlib.sha256(blob).hexdigest()
    facts["digest_match"] = facts["sha256"] == validator.digest
    facts["frames_verified"] = False
    recording(blob, validator.session, validator.originals)
    facts["frames_verified"] = True
    require(facts["digest_match"], "committed digest mismatch")
    require(facts["exit"] != 0 or len(names) == 1, "successful exit with retained staging")


def inspect_exit(work, validator, status):
    files = {}
    residue = []
    for path in sorted(work.rglob("*")):
        m = path.lstat()
        name = str(path.relative_to(work))
        fid = [m.st_dev, m.st_ino]
        files[name] = {"id": fid, "links": m.st_nlink, "mode": m.st_mode, "size": m.st_size}
        if fid == validator.staging and name != "fresh.isds":
            residue.append(name)
    final = files.get("fresh.isds", {})
    actual = final.get("id")
    committed = actual is not None and actual == validator.staging
    facts = {
        "exit": status,
        "staging": validator.staging,
        "staging_name": validator.staging_name,
        "destination": actual,
        "committed": committed,
        "residue": residue,
        "opens": len(list(work.glob("open-*"))),
        "callbacks": files.get("callbacks", {}).get("size", 0),
        "appends": len(list(work.glob("append-*"))),
        "measured": (work / "measured").exists(),
    }
    directory = validator.directory
    try:
        if committed:
            read_destination(work, validator, facts)
        elif actual is not None:
            facts["conflict"] = "destination identity differs from staging"
            require(
                list(private_id((work / "fresh.isds").lstat())) == validator.sentinel == actual,
                "untrusted destination identity",
            )
    except (OSError, ValueError) as error:
        facts["verification_error"] = str(error)
        raise
    finally:
        store(directory / "inventory.json", json.dumps({**facts, "files": files}).encode())
    return facts


def check_cleanup(work, facts, action, events, directory):
    partial = list(work.glob("*.partial"))
    if action == "retain":
        require(
            facts["residue"] == [facts["staging_name"]]
            and partial == [work / facts["staging_name"]]
            and facts["committed"]
            and facts["digest_match"]
            and facts["frames_verified"],
            "missing verified two-name publication",
        )
        require(
            events.index({"committed": True}) < events.index("staging cleanup unresolved")
            and "cleaned" not in events,
            "lost unlink failure",
        )
        if facts["case"] == "ok":
            error = json.loads((directory / "out").read_bytes())["error"]
            require(
                facts["exit"] == 1
                and error["code"] == "recording_io"
                and "Permission denied" in error["message"]
                and "already committed" in error["message"],
                "missing cleanup report",
            )
        return
    if action != "substitute":
        require(not partial and not facts["residue"], "unexpected staging residue")
        return
    require(facts["residue"] == ["original"] and len(partial) == 1, "missing original or sentinel")
    original = work / "original"
    require(original.lstat().st_nlink == partial[0].lstat().st_nlink == 1, "unexpected links")
    require(partial[0].read_bytes() == SENTINEL, "sentinel damaged")
    store(directory / "sentinel", partial[0].read_bytes())
    store(directory / "residue", original.read_bytes())
    require("staging cleanup unresolved" in events and "cleaned" not in events, "cleanup status")
    error = json.loads((directory / "out").read_bytes())["error"]
    if facts["case"] != "drop":
        require("staging identity changed" in error["cleanup"][-1]["message"], "lost cleanup error")
    if facts["pause"] == "closed":
        require("publication denied" in error["message"], "lost primary denial")
