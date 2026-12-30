"""Raw MCP framing checks against the simulator, independent of SDK validation."""

import contextlib
import json
import select
import subprocess
import sys
import tempfile
from pathlib import Path


class Pipe:
    def __init__(self, binary, home):
        self.p = subprocess.Popen(
            [binary, "mcp", "--simulate"],
            cwd=home,
            env={"HOME": home},
            stdin=-1,
            stdout=-1,
            stderr=-1,
        )
        self.seq = 0

    def send(self, method, params=None, notify=False):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if not notify:
            self.seq += 1
            message["id"] = str(self.seq)
        self.p.stdin.write(json.dumps(message).encode() + b"\n")
        self.p.stdin.flush()

    def receive(self):
        assert select.select([self.p.stdout], [], [], 7)[0], "missing response"
        raw = self.p.stdout.readline()
        assert raw.endswith(b"\n"), raw[:100]
        reply = json.loads(raw)
        assert reply["jsonrpc"] == "2.0"
        return reply, len(raw)

    def request(self, method, params=None, error=None):
        self.send(method, params)
        reply, _ = self.receive()
        assert reply["id"] == str(self.seq), reply
        if error:
            print(method, params, reply)
            assert reply["error"]["code"] == error
        else:
            return reply["result"]

    def initialize(self):
        info = self.request(
            "initialize",
            {
                "clientInfo": {"name": "wire", "version": "1"},
                "protocolVersion": "2025-06-18",
                "capabilities": {},
            },
        )
        assert info["protocolVersion"] == "2025-06-18"
        self.send("notifications/initialized", notify=True)
        assert self.request("ping") == {}

    def tool(self, name, args=None, error=None):
        reply = self.request("tools/call", {"name": name, "arguments": args or {}})
        data = reply["structuredContent"]
        assert json.loads(reply["content"][0]["text"]) == data
        assert reply["isError"] == bool(error), data.get("error")
        if error:
            assert data["error"]["code"] == error, data
            if error == "unsupported_settings":
                message = data["error"]["message"]
                assert "capabilities" in message and "session" in message, message
                assert "identify" not in message and "--device" not in message
        return data

    def exit(self, code=0, marker=b""):
        status = self.p.wait(timeout=8)
        err = self.p.stderr.read()
        print(self.p.pid, "exit", status, err)
        assert status == code and (marker in err if marker else not err)
        return err

    def close(self):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait(timeout=5)


def invalid(binary, home):
    with contextlib.closing(Pipe(binary, home)) as wire:
        wire.p.stdin.write(b"{\n")
        wire.p.stdin.flush()
        error, _ = wire.receive()
        print("malformed", error)
        assert error["id"] is None and error["error"]["code"] == -32700
        wire.request("tools/list", error=-32002)
        wire.request("initialize", {}, -32602)
        wire.initialize()
        wire.request("initialize", {}, -32600)
        wire.request("missing", error=-32601)
        wire.request("tools/call", {"name": "missing"}, -32602)
        wire.request("tools/call", {"name": "claim", "arguments": []}, -32602)
        print(wire.request("tools/list"))
        before = wire.tool("status")
        claim = {k: before[k] for k in ("session", "epoch")}
        wire.send("tools/call", {"name": "claim", "arguments": claim}, notify=True)
        after = wire.tool("status")
        print("id-less claim", before, after)
        assert (
            before["controller"] == after["controller"] == "0"
            and before["epoch"] == after["epoch"]
        )
        grant = wire.tool("claim", claim)
        config = {k: grant[k] for k in ("session", "epoch", "revision")}
        config.update(rate_hz=1000000, samples_per_channel=1600)
        target = grant["capture_id"]
        if not target:
            for _ in range(100):
                target = wire.tool("status")["capture_id"]
                if target:
                    break
        for name, args, code in [
            ("status", {"source": "device"}, "invalid_arguments"),
            ("configure", dict(config, rate_hz="1000000"), "invalid_arguments"),
            ("configure", dict(config, rate_hz=31), "unsupported_settings"),
            ("configure", dict(config, extra=0), "invalid_arguments"),
            ("configure", dict(config, session=str(2**64)), "invalid_arguments"),
            ("release", {}, "invalid_arguments"),
            ("measure", {"capture_id": target, "channel": 99}, "unsupported_settings"),
            ("capture", {"capture_id": dict(target, number="0")}, "invalid_arguments"),
            (
                "capture",
                {"capture_id": dict(target, number=str(2**64))},
                "invalid_arguments",
            ),
        ]:
            print(name, args, wire.tool(name, args, code))
        after = wire.tool("status")
        print("invalid tool calls", grant, after)
        assert all(
            after[k] == grant[k]
            for k in ("accepted", "revision", "controller", "epoch")
        )
        wire.p.stdin.write(b" " * 65537)
        wire.p.stdin.flush()
        wire.exit(2, b"65536")
        assert not wire.p.stdout.read()
    for flags in ([], ["--simulate", "--json"]):
        p = subprocess.run(
            [binary, "mcp", *flags],
            cwd=home,
            env={"HOME": home},
            input=b"",
            capture_output=True,
            timeout=5,
            check=False,
        )
        print(flags, p.returncode, p.stderr)
        assert p.returncode == 2 and not p.stdout and p.stderr
        assert b"--simulate" in p.stderr and b"--device" not in p.stderr


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(
        dir="/private/tmp" if sys.platform == "darwin" else None
    ) as root:
        invalid(Path(sys.argv[1]).resolve(), root)
