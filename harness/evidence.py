"""Private, exclusive output for trusted local checkouts."""

import hashlib
import json
import os
import re
import secrets
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def output():
    path = Path(os.environ.get("ISDS_HARNESS_OUTPUT", ROOT / ".harness-runs"))
    if not path.is_absolute() or path.resolve() != path:
        raise ValueError("Output must be absolute and canonical")
    path.mkdir(mode=0o700, exist_ok=True)
    info = path.lstat()
    if not path.is_dir() or info.st_uid != os.geteuid() or info.st_mode & 0o077:
        raise ValueError("Output must be a private owned directory")
    return path


class Evidence:
    MAX_FILES = 2048
    MAX_BYTES = 256 << 20
    # Shutdown can still need a modal PNG, Docker disposition and final manifest.
    RESERVE = 12 << 20

    def __init__(self, kind):
        self.run = secrets.token_hex(16)
        self.path = output() / self.run
        self.path.mkdir(mode=0o700)
        self.files = []
        self.total = 0
        self.kind = kind

    def room(self, count, size, terminal=False):
        return len(self.files) + count <= self.MAX_FILES - (
            0 if terminal else 3
        ) and self.total + size <= self.MAX_BYTES - (0 if terminal else self.RESERVE)

    def save(self, name, data, *, terminal=False):
        if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}\.(png|json|log)", name):
            raise ValueError("Unsafe artifact")
        if not self.room(1, len(data), terminal):
            raise RuntimeError("Evidence quota exceeded")
        if self.path.resolve() != self.path:
            raise ValueError("Output changed")
        with (self.path / name).open("xb") as stream:
            stream.write(data)
        self.total += len(data)
        entry = dict(
            name=name,
            size=len(data),
            sha256=digest(data),
            timestamp=time.time(),
            monotonic=time.monotonic(),
        )
        self.files.append(entry)
        return entry

    def report(self, name, data, *, terminal=False):
        return self.save(
            name + ".json", json.dumps(data, sort_keys=True).encode(), terminal=terminal
        )

    def finish(self, result):
        self.report(
            "manifest",
            dict(run=self.run, kind=self.kind, result=result, files=self.files),
            terminal=True,
        )
