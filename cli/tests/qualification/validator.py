"""Trusted parent side of the restricted protocol. Never launches a command."""

import hashlib
import json
import os
import shutil
import stat
import time

from oracle import SETTINGS, output, recording, require, screen, transaction

SECOND = 10**9
LIMIT = 64 << 20


def now():
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)


def identity(path):
    m = path.lstat()
    require(stat.S_ISREG(m.st_mode) and m.st_uid == os.geteuid(), "unsafe file")
    return [m.st_dev, m.st_ino]


def store(path, data):
    with path.open("xb") as f:
        require(f.write(data) == len(data), "short write")
        f.flush()
        os.fsync(f.fileno())
        fid = os.fstat(f.fileno())
    require(
        identity(path) == [fid.st_dev, fid.st_ino]
        and fid.st_nlink == 1
        and stat.S_IMODE(fid.st_mode) == 0o600,
        "private file",
    )
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW), "rb") as f:
        saved = f.read(len(data) + 1)
    require(saved == data, "readback")
    return saved


def sequence(command):
    if command == "record":
        pull = ["source", "transaction", "original", "append", "appended"]
        return ["start", "created", "reserved", "ready"] + pull * 2 + ["staged", "link", "end", "report"]
    steps = ["start", "reserved", "source", "transaction"]
    if command != "identify":
        steps.append("original")
    if command == "measure":
        steps.append("measure")
    return steps + ["end", "report"]


class Validator:
    def __init__(self, directory, pid, command, launch, lock, marker):
        self.directory, self.pid, self.command = directory, pid, command
        self.launch, self.deadline = launch, launch + 5 * SECOND
        self.lock, self.marker = lock, marker
        self.originals, self.steps = [], sequence(command)
        self.number = self.index = 0
        self.session = self.nonce = self.staging = self.digest = None
        self.files = {}
        self.challenges = set()

    def check(self):
        require(now() < min(self.deadline, self.launch + 30 * SECOND), "progress")
        require(
            sum(p.lstat().st_size for p in self.directory.iterdir()) + (2 << 20) < LIMIT
            and shutil.disk_usage(self.directory).free >= LIMIT,
            "space",
        )
        for p, (fid, digest) in self.files.items():
            require(
                identity(p) == fid
                and p.lstat().st_nlink == 1
                and hashlib.sha256(p.read_bytes()).digest() == digest,
                "changed evidence",
            )

    def accept(self, body):
        self.check()
        require(self.index < len(self.steps) and 0 < len(body) <= 1 << 20, "message")
        path = self.directory / f"{self.index:02}.json"
        message = json.loads(store(path, body))
        self.files[path] = identity(path), hashlib.sha256(body).digest()
        key, data = message["key"], message["data"]
        nonce, pid, command, session, number, seq, phase, challenge = key
        if self.index == 0:
            self.nonce = nonce
        require(
            phase == self.steps[self.index]
            and seq == self.index + 1
            and pid == self.pid
            and command == self.command
            and nonce == self.nonce
            and challenge not in self.challenges,
            "sequence",
        )
        self.challenges.add(challenge)
        if phase == "source":
            self.number += 1
            require(now() < self.launch + 15 * SECOND and self.number <= 2, "admission")
        if phase in ("ready", "original") and self.session is None:
            require(type(session) is int and 0 <= session < 2**64, "missing identity")
            self.session = session
        require(number == self.number and session == self.session, "identity")
        if phase == "start":
            require(data == self.marker, "wrong executable")
        elif phase == "created":
            self.staging = data
        elif phase == "reserved":
            require(data == self.lock, "reservation changed")
        elif phase == "ready":
            require(data == "observer", "not owner observer")
        elif phase == "report":
            raw = (self.directory / "out").read_bytes()
            require(raw.endswith(b"\n") and raw.count(b"\n") == 1, "missing report")
            result = json.loads(raw)
            require(
                result
                == {
                    "version": 1,
                    "command": command,
                    "source": "device",
                    "ok": True,
                    "result": result.get("result"),
                },
                "report envelope",
            )
            if command in ("capture", "measure"):
                output(
                    result["result"], session, 1, self.originals[0], 1 if command == "measure" else None
                )
            elif command == "record":
                require(
                    result["result"]
                    == {
                        "path": "fresh.isds",
                        "format_version": 1,
                        "frames": "2",
                        "stop_reason": "limit",
                        "requested": SETTINGS,
                        "channel_ids": [1, 2],
                    },
                    "summary",
                )
            else:
                require(
                    result["result"]
                    == {
                        "model": "ISDS205C(1.1)",
                        "channel_ids": [1, 2],
                        "advertised_hz": [1000000, 4000000, 8000000, 16000000, 48000000],
                        "capture_rates_hz": [1000000],
                        "min_samples": 16384,
                        "max_samples": 16384,
                    },
                    "identify",
                )
        elif phase == "transaction":
            transaction(data["trace"], command == "identify")
            if command == "identify":
                require(data["raw"] is None, "unexpected input")
            else:
                raw = data["raw"]
                require(raw["elapsed_ns"] > 0, "duration")
                screen(bytes(raw["codes"]))
                self.originals.append(raw)
        elif phase in ("staged", "link"):
            if phase == "staged":
                require(data["id"] == self.staging, "staging identity")
                blob = bytes(data["bytes"])
                recording(blob, session, self.originals)
                self.digest = hashlib.sha256(blob).hexdigest()
            else:
                require(data == self.staging and self.digest, "unverified link")
        elif phase in ("source", "appended", "end"):
            count = number - (phase == "source")
            require(
                data
                == {
                    "charged": count,
                    "suppressed": 0,
                    "dispatched": count,
                    "success": count,
                    "failure": 0,
                    "verified": count,
                    "appended": count if command == "record" else 0,
                },
                "attempt balance",
            )
        self.check()
        if (
            phase == "original"
            or (phase == "transaction" and command == "identify")
            or (phase == "appended" and number == 2)
            or (phase == "end" and command != "record")
        ):
            self.deadline = now() + 5 * SECOND
        self.index += 1
        return json.dumps(key, separators=(",", ":")).encode()
