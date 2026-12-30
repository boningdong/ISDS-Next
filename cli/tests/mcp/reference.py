# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.26.0"]
# ///
"""Run the official client and CLI against one explicitly simulated session."""

import asyncio
import contextlib
import importlib.metadata
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


@contextlib.asynccontextmanager
async def sdk(binary, home):
    params = StdioServerParameters(
        command=str(binary), args=["mcp", "--simulate"], cwd=home, env={"HOME": home}
    )
    async with stdio_client(params) as streams, ClientSession(*streams) as client:
        info = await client.initialize()
        assert info.protocolVersion == "2025-06-18" and info.capabilities.tools
        await client.send_ping()
        print("SDK", importlib.metadata.version("mcp"), info)
        yield client


async def call(client, name, args=None, error=None):
    reply = await client.call_tool(name, args or {})
    data = reply.structuredContent
    assert len(reply.content) == 1 and json.loads(reply.content[0].text) == data
    assert reply.isError == bool(error), (name, data.get("error"))
    if error:
        assert data["error"]["code"] == error, data
    print(
        "SDK",
        name,
        args or {},
        data.get("capture_id", data) if name in ("capture", "measure") else data,
    )
    return data


def cli(binary, home, *args, error=None):
    cmd = [binary, *args, "--simulate", "--json"]
    proc = subprocess.run(
        cmd, check=False, cwd=home, env={"HOME": home}, capture_output=True, timeout=5
    )
    data = json.loads(proc.stdout)
    assert not proc.stderr and proc.returncode == int(bool(error)), (proc.stderr, data)
    print(
        "CLI",
        *cmd,
        "exit",
        proc.returncode,
        data.get("error") or data["result"].get("capture_id"),
    )
    if error:
        assert data["error"]["code"] == error
    else:
        return data["result"]


def basis(state):
    return {key: state[key] for key in ("session", "epoch")}


def change(state, rate=1000000, count=1600):
    return dict(
        basis(state),
        revision=state["revision"],
        rate_hz=rate,
        samples_per_channel=count,
    )


async def discover(client):
    actual = {t.name: t for t in (await client.list_tools()).tools}
    expected = {
        "status": [],
        "capabilities": [],
        "capture": ["capture_id"],
        "measure": ["capture_id", "channel"],
        "claim": ["session", "epoch"],
        "release": ["session", "epoch"],
        "configure": ["session", "epoch", "revision", "rate_hz", "samples_per_channel"],
    }
    assert actual.keys() == expected.keys()
    for name, fields in expected.items():
        tool = actual[name]
        schema = tool.inputSchema
        print(name, tool.description, schema)
        assert (
            tool.description
            and schema["type"] == "object"
            and not schema["additionalProperties"]
        )
        assert set(fields) == set(schema["required"]) == set(schema["properties"])
        for field, spec in schema["properties"].items():
            if field == "capture_id":
                assert spec["type"] == "object" and set(spec["required"]) == {
                    "session",
                    "origin",
                    "number",
                }
                assert all(s["type"] == "string" for s in spec["properties"].values())
            else:
                assert spec["type"] == (
                    "integer"
                    if field in ("channel", "rate_hz", "samples_per_channel")
                    else "string"
                )


def compare(replies, target, revision):
    for name, (wire, command) in replies.items():
        assert (
            wire == command
            and wire["capture_id"] == target
            and wire["revision"] == revision
        )
        assert (
            wire["requested"]
            == wire["applied"]
            == {"rate_hz": 1000000, "samples_per_channel": 1600}
        )
        if name == "measure":
            pulse = wire["measurement"]["pulse"]
            assert (
                abs(pulse["frequency_hz"] - 2500) < 1e-9
                and abs(pulse["duty"] - 0.4) < 1e-9
            )
            print("measurement parity", wire)
        else:
            counts = [
                (ch["id"], len(ch["samples"]), ch["unit"]) for ch in wire["channels"]
            ]
            assert counts == [(1, 1600, "V"), (2, 1600, "V")]
            print(
                "all samples equal",
                counts,
                {k: v for k, v in wire.items() if k != "channels"},
            )


async def parity(client, binary, home, fixture):
    # Both events can arrive in either order as the worker starts before publication.
    async def event():
        line = (await fixture.stderr.readline()).decode().strip()
        print("fixture", line)
        return line

    events = [await event(), await event()]
    await discover(client)
    initial = await call(client, "status")
    session = initial["session"]
    assert (
        sorted(events) == [f"held {session} 1", f"ready {session}"]
        and not initial["owner"]
    )
    assert (
        await call(client, "capabilities")
        == cli(binary, home, "inspect")["capabilities"]
    )
    grant = await call(client, "claim", basis(initial))
    accepted = await call(client, "configure", change(grant))
    assert (
        accepted["latest"] == "0"
        and accepted["pending"]
        and accepted["revision"] == "2"
    )
    fixture.stdin.write(b"resume\n")
    assert await event() == f"held {session} 4"
    state = await call(client, "status")
    assert (
        state["oldest"] == "1"
        and state["latest"] == "3"
        and state["latest_revision"] == "2"
    )
    assert cli(binary, home, "inspect") == {
        k: v for k, v in state.items() if k not in ("owner", "peer")
    }
    target = {"origin": "simulated", "session": session, "number": "2"}
    first = await call(client, "capture", {"capture_id": dict(target, number="1")})
    assert first["revision"] == "1" and first["requested"] == initial["accepted"]
    replies = {}
    for name, options in (("capture", {}), ("measure", {"channel": 1})):
        args = dict(options, capture_id=target)
        cmd = [name, "--capture-id", f"simulated:{session}:2"]
        if options:
            cmd += ["--channel", "1"]
        replies[name] = (await call(client, name, args), cli(binary, home, *cmd))
        for bad, code in (
            (dict(target, session=str(int(session) ^ 1)), "capture_foreign"),
            (dict(target, number="4"), "capture_unavailable"),
            (dict(target, number="9007199254740993"), "capture_unavailable"),
        ):
            await call(client, name, dict(options, capture_id=bad), code)
    compare(replies, target, "2")
    assert await call(client, "status") == state
    fixture.stdin.write(b"resume\n")
    while int((later := cli(binary, home, "inspect"))["oldest"]) <= 2:
        await asyncio.sleep(0.08)
    assert later["session"] == session
    print("after eviction", later)
    for name in replies:
        cmd = [name, "--capture-id", f"simulated:{session}:2"]
        opts = {"capture_id": target}
        if name == "measure":
            opts["channel"] = 1
            cmd += ["--channel", "1"]
        await call(client, name, opts, "capture_expired")
        cli(binary, home, *cmd, error="capture_expired")
    compare(replies, target, "2")
    await call(client, "release", basis(grant))


async def run(binary, helper):
    with tempfile.TemporaryDirectory(
        dir="/private/tmp" if sys.platform == "darwin" else None
    ) as home:
        proc = await asyncio.create_subprocess_exec(
            helper,
            "--ignored",
            "--exact",
            "gated",
            "--nocapture",
            stdin=-1,
            stderr=-1,
            cwd=home,
            env={"HOME": home},
        )
        try:
            async with asyncio.timeout(35):
                # Do not start an electing client until discovery is published.
                while not Path(home, ".isds", "simulator").exists():
                    assert proc.returncode is None
                    await asyncio.sleep(0.01)
                async with sdk(binary, home) as client:
                    await parity(client, binary, home, proc)
        finally:
            proc.stdin.close()
            await asyncio.wait_for(proc.wait(), 5)
            if proc.returncode:
                print(await proc.stderr.read())
            assert proc.returncode == 0


if __name__ == "__main__":
    asyncio.run(run(*(Path(p).resolve() for p in sys.argv[1:])))
