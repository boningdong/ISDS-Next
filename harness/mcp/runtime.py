"""Host lifecycle. No testing adapter is selected from client input."""

import base64
import struct
import time
import resource
import sys
import zlib
from ..controller import Rejected
from ..evidence import Evidence
from ..container.connection import Connection


def image_bytes(encoded):
    data = base64.b64decode(encoded, validate=True)
    if not data.startswith(b"\x89PNG\r\n\x1a\n") or len(data) > 10 << 20:
        raise ValueError("Invalid PNG")
    offset = 8
    chunks = []
    while offset < len(data):
        size, tag = struct.unpack_from(">I4s", data, offset)
        end = offset + 8 + size
        if zlib.crc32(data[offset + 4 : end]) != struct.unpack_from(">I", data, end)[0]:
            raise ValueError("PNG checksum")
        chunks.append(tag)
        offset = end + 4
    if chunks[:1] != [b"IHDR"] or chunks[-1:] != [b"IEND"] or b"IDAT" not in chunks:
        raise ValueError("PNG framing")
    w, h = struct.unpack_from(">II", data, 16)
    if not 0 < w <= 1600 or not 0 < h <= 1000:
        raise ValueError("PNG dimensions")
    return data, w, h


class Runtime:
    def __init__(self, recovery=False, factory=Connection):
        self.factory = factory
        self.recovery = recovery
        self.connection = self.evidence = None
        self.generation = 0
        self.stage = "idle"
        self.failure = None
        self.transport_stats = {}
        self.source = "linux-native" if factory is Connection else "protocol-fixture"

    def status(self):
        return dict(
            stage=self.stage,
            generation=self.generation,
            source=self.source,
            runId=self.evidence.run if self.evidence else None,
            failure=self.failure,
        )

    def save_image(self, result, terminal=False):
        if "png" in result:
            data, w, h = image_bytes(result["png"])
            result["image"] = dict(
                width=w,
                height=h,
                units="pixels",
                artifact=self.evidence.save(
                    f"capture-{len(self.evidence.files):04}.png",
                    data,
                    terminal=terminal,
                ),
            )

    def invoke(self, name, args):
        start = time.monotonic()
        if name == "status":
            return self.status()
        if name == "start":
            if self.connection:
                raise Rejected("ALREADY_STARTED")
            self.evidence = Evidence(self.source)
            self.connection = self.factory(self.evidence, self.recovery)
            self.stage = "preflight"
            self.generation = 1
            self.failure = None
            self.connection.open()
        else:
            if not self.evidence or (args["runId"], args["generation"]) != (
                self.evidence.run,
                self.generation,
            ):
                raise Rejected("STALE_GENERATION")
            if name == "list_artifacts":
                return dict(**self.status(), files=list(self.evidence.files))
            if not self.connection:
                raise Rejected("NOT_RUNNING")
        if name == "stop":
            return self.close()
        # Restart can retain both a close confirmation and a fresh launch PNG.
        files, mib = (3, 21) if name == "restart" else (2, 11)
        if not self.evidence.room(files, mib << 20):
            raise Rejected("EVIDENCE_FULL")
        if name == "restart":
            self.stage = "restarting"
            closed = self.connection.call("stop", {})
            self.save_image(closed)
            self.generation += 1
            self.failure = None
        elif name != "start" and self.stage != "running":
            raise Rejected("NOT_RUNNING")
        if name in ("start", "restart"):
            self.stage = "starting"
        result = self.connection.call("start" if name == "restart" else name, args)
        if name == "diagnostics":
            usage = resource.getrusage(resource.RUSAGE_SELF)
            result.update(
                serverPeakBytes=usage.ru_maxrss
                * (1 if sys.platform == "darwin" else 1024),
                serverCpuSeconds=usage.ru_utime + usage.ru_stime,
            )
        self.save_image(result)
        if result.get("failed"):
            self.stage = "failed"
            self.failure = "CRASH"
        else:
            self.stage = "running"
        self.evidence.report(
            f"event-{len(self.evidence.files):04}",
            dict(
                tool=name,
                generation=self.generation,
                elapsed=time.monotonic() - start,
                result={k: v for k, v in result.items() if k != "png"},
            ),
        )
        if "dragUncertain" in result:
            # The input may already have taken effect. Keep its trace before refusal.
            raise Rejected("DRAG_UNCERTAIN")
        return {**self.status(), **result}

    def close(self):
        if not self.connection:
            return self.status()
        result = {}
        stage = self.stage
        self.stage = "closing"
        try:
            try:
                if stage == "running":
                    result = self.connection.call("stop", {})
                    self.save_image(result, terminal=True)
            finally:
                self.connection.close()
            self.stage = "failed" if self.failure else "stopped"
        except Exception:
            self.stage = "failed"
            self.failure = "CLEANUP_FAILED"
            raise
        finally:
            self.connection = None
            try:
                self.evidence.finish(
                    {
                        **self.status(),
                        "transport": self.transport_stats,
                        **{k: v for k, v in result.items() if k != "png"},
                    }
                )
            except Exception:
                self.stage = "failed"
                self.failure = "MANIFEST_FAILED"
                raise
        return {**self.status(), **result}
