"""Independent client for both the protocol fixture and public native entry."""

import base64
import hashlib
import io
import json
import os
from contextlib import asynccontextmanager
from ..evidence import ROOT, output


def launch(native, recovery=False):
    if native:
        return ["sh", str(ROOT / "harness/container/docker-harness.sh"), "mcp"] + (
            ["--recovery"] if recovery else []
        )
    import sys

    return [sys.executable, "-B", "-m", "harness.tests.fixture"]


@asynccontextmanager
async def sdk(native=True, recovery=False):
    from mcp import ClientSession, StdioServerParameters
    from mcp.client.stdio import stdio_client

    cmd, *args = launch(native, recovery)
    env = {
        k: os.environ[k]
        for k in ("PATH", "ISDS_HARNESS_OUTPUT", "ISDS_HARNESS_OWNER", "DOCKER_CONTEXT")
        if k in os.environ
    }
    server = StdioServerParameters(command=cmd, args=args, cwd=str(ROOT), env=env)
    async with stdio_client(server) as streams, ClientSession(*streams) as session:
        info = await session.initialize()
        assert info.protocolVersion == "2025-06-18"
        await session.send_ping()
        names = {t.name for t in (await session.list_tools()).tools}
        assert ("desktop_recover" in names) == recovery
        assert {
            "desktop_" + k
            for k in (
                "start",
                "status",
                "stop",
                "restart",
                "snapshot",
                "find",
                "pointer",
                "keyboard",
                "resize",
                "screenshot",
                "prepare_dialog",
                "diagnostics",
                "list_artifacts",
            )
        } <= names
        yield Client(session, native)


class Client:
    def __init__(self, session, native):
        self.session = session
        self.native = native
        self.state = {}
        self.image = None

    def identity(self):
        return {k: self.state[k] for k in ("runId", "generation")}

    async def call(self, name, *, error=None, **args):
        if name not in ("start", "status"):
            if name not in ("snapshot", "find", "restart", "stop", "list_artifacts"):
                args.setdefault("snapshot", self.state["snapshot"])
            args = {**self.identity(), **args}
        response = await self.session.call_tool("desktop_" + name, args)
        data = response.structuredContent
        assert data == json.loads(response.content[0].text)
        assert response.isError == bool(error), (
            name,
            data.get("error"),
            data.get("status"),
        )
        if error:
            assert data["error"]["code"] == error, data
            return data
        if len(response.content) > 1:
            from PIL import Image

            raw = base64.b64decode(response.content[1].data, validate=True)
            meta = data["image"]
            self.image = Image.open(io.BytesIO(raw))
            self.image.load()
            assert self.image.size == (meta["width"], meta["height"])
            file = meta["artifact"]
            assert hashlib.sha256(raw).hexdigest() == file["sha256"]
            assert (output() / data["runId"] / file["name"]).read_bytes() == raw
        elif name == "screenshot":
            raise AssertionError("Missing screenshot")
        if "ui" in data:
            self.state = data
        return data


async def smoke(native):
    async with sdk(native) as client:
        first = await client.call("start")
        assert first["source"] == ("linux-native" if native else "protocol-fixture")
        old = client.identity()
        await client.call("snapshot")
        name = "Simulator" if native else "Grid"
        found = await client.call("find", text=name)
        node = next(n for n in found["ui"]["nodes"] if n["name"] == name)
        args = dict(action="click", ref=node["ref"])
        changed = await client.call("pointer", **args)
        if native:
            import asyncio

            for _ in range(30):
                if "Simulated" in changed["ui"]["text"]:
                    break
                await asyncio.sleep(0.1)
                changed = await client.call("snapshot")
            assert changed["session"]["owner"]
        else:
            assert changed["ui"]["nodes"][0]["pressed"]
        await client.call("screenshot")
        await client.call("restart")
        await client.call("pointer", error="STALE_GENERATION", **old, **args)
        await client.call("pointer", error="STALE_TARGET", **args)
        await client.call("stop")
        assert (await client.call("status"))["stage"] == "stopped"
        print("SDK lifecycle and PNG", first["source"], first["runId"])
