"""Reconcile the private fixture home before attempting to parse child diagnostics."""

import hashlib
import json
import stat

from oracle import recording, require
from validator import store

SENTINEL = b"preserve this unrelated sentinel"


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
        "destination": actual,
        "committed": committed,
        "residue": residue,
        "opens": len(list(work.glob("open-*"))),
        "callbacks": files.get("callbacks", {}).get("size", 0),
        "appends": len(list(work.glob("append-*"))),
        "measured": (work / "measured").exists(),
    }
    directory = validator.directory
    store(directory / "inventory.json", json.dumps({**facts, "files": files}).encode())
    if committed:
        require(
            stat.S_ISREG(final["mode"]) and stat.S_IMODE(final["mode"]) == 0o600 and final["links"] == 1,
            "destination permissions",
        )
        blob = (work / "fresh.isds").read_bytes()
        store(directory / "committed", blob)
        require(hashlib.sha256(blob).hexdigest() == validator.digest, "committed bytes")
        recording(blob, validator.session, validator.originals)
    return facts


def check_cleanup(work, facts, action, events, directory):
    partial = list(work.glob("*.partial"))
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
