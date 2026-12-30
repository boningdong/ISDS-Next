"""Bounded newline JSON-RPC: one outstanding tool; status remains available."""

import asyncio
import json
import os
import signal
import sys
from ..controller import Rejected
from .runtime import Runtime
from .tools import catalog, validate

MAX_INPUT = 65536


def invalid_number(_):
    raise ValueError("nonfinite number")


def unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate key")
    return result


def tool_result(result, error=False):
    image = result.pop("png", None)
    content = [dict(type="text", text=json.dumps(result))]
    if image:
        content.append(dict(type="image", mimeType="image/png", data=image))
    return dict(content=content, structuredContent=result, isError=error)


class Server:
    def __init__(self, runtime):
        self.runtime = runtime
        self.catalog = catalog(runtime.recovery)
        self.phase = "new"
        self.work = None
        self.cancelled = False
        self.failed = False
        self.lock = asyncio.Lock()
        self.writers = 0
        self.stats = runtime.transport_stats
        self.stats.update(
            writerHighWater=0,
            mutationHighWater=0,
            busy=0,
            blockedWrites=0,
            writerSeconds=0.0,
        )

    async def reply(self, request, result=None, error=None):
        packet = dict(jsonrpc="2.0", id=request)
        if error:
            packet["error"] = dict(code=error[0], message=error[1])
        else:
            packet["result"] = result
        data = memoryview(json.dumps(packet).encode() + b"\n")
        if len(data) > 16 << 20:
            raise ValueError("Oversized output")
        self.writers += 1
        start = None
        self.stats["writerHighWater"] = max(self.writers, self.stats["writerHighWater"])
        try:
            async with self.lock:
                if self.failed:
                    return
                start = asyncio.get_running_loop().time()
                async with asyncio.timeout(5):
                    while data:
                        try:
                            data = data[os.write(1, data) :]
                        except BlockingIOError:
                            self.stats["blockedWrites"] += 1
                            await asyncio.sleep(0.01)
        except (OSError, TimeoutError):
            self.failed = True
            self.runtime.failure = "OUTPUT_FAILED"
            self.transport.close()
        finally:
            self.writers -= 1
            if start is not None:
                self.stats["writerSeconds"] = max(
                    self.stats["writerSeconds"],
                    asyncio.get_running_loop().time() - start,
                )

    def rejected(self, code):
        return tool_result(
            dict(
                error=dict(
                    code=code,
                    message="Inspect desktop_status and refresh the snapshot; do not replay input.",
                ),
                status=self.runtime.status(),
            ),
            True,
        )

    async def call(self, id, name, args):
        try:
            result = await asyncio.to_thread(self.runtime.invoke, name, args)
            response = tool_result(result)
        except Rejected as exc:
            response = self.rejected(str(exc))
        except Exception as exc:
            print(type(exc).__name__, str(exc)[:512], file=sys.stderr)
            if self.runtime.failure not in ("CLEANUP_FAILED", "MANIFEST_FAILED"):
                self.runtime.failure = (
                    "PREREQUISITE_FAILED"
                    if self.runtime.stage == "preflight"
                    else "TOOL_FAILED"
                )
            try:
                await asyncio.to_thread(self.runtime.close)
            except Exception:
                self.failed = True
            response = self.rejected(self.runtime.failure)
        try:
            if not self.cancelled:
                await self.reply(id, response)
        finally:
            # Keep the mutation slot until the worker and any revocation finish.
            if self.cancelled and self.runtime.connection:
                try:
                    await asyncio.to_thread(
                        self.runtime.connection.call, "revoke_dialog", {}
                    )
                except Exception:
                    self.runtime.failure = "REVOCATION_FAILED"
                    await asyncio.to_thread(self.runtime.close)

    async def dispatch(self, packet):
        if (
            not isinstance(packet, dict)
            or packet.get("jsonrpc") != "2.0"
            or type(packet.get("method")) is not str
        ):
            return await self.reply(None, error=(-32600, "Invalid request"))
        method = packet["method"]
        params = packet.get("params", {})
        if "id" not in packet:
            if method == "notifications/initialized" and self.phase == "initializing":
                self.phase = "ready"
            if (
                method == "notifications/cancelled"
                and isinstance(params, dict)
                and self.work
                and not self.work.done()
                and params.get("requestId") == self.request
            ):
                self.cancelled = True
            return
        id = packet["id"]
        if type(id) not in (int, str) or not isinstance(params, dict):
            return await self.reply(None, error=(-32600, "Invalid request"))
        if method == "ping":
            return await self.reply(id, {})
        if method == "initialize" and self.phase == "new":
            if not all(
                k in params for k in ("protocolVersion", "clientInfo", "capabilities")
            ):
                return await self.reply(id, error=(-32602, "Invalid initialization"))
            self.phase = "initializing"
            return await self.reply(
                id,
                dict(
                    protocolVersion="2025-06-18",
                    capabilities={"tools": {}},
                    serverInfo=dict(name="isds-desktop-tests", version="1.0.0"),
                ),
            )
        if self.phase != "ready":
            return await self.reply(id, error=(-32002, "Not initialized"))
        if method == "tools/list":
            return await self.reply(id, dict(tools=list(self.catalog.values())))
        if method != "tools/call":
            return await self.reply(id, error=(-32601, "Unknown method"))
        name = params.get("name")
        if (
            type(name) is not str
            or name not in self.catalog
            or params.keys() - {"_meta", "name", "arguments"}
        ):
            return await self.reply(id, error=(-32602, "Unknown tool or parameter"))
        args = params.get("arguments", {})
        try:
            validate(self.catalog[name], args)
        except Rejected as exc:
            return await self.reply(id, self.rejected(str(exc)))
        if name == "desktop_status":
            return await self.reply(id, tool_result(self.runtime.status()))
        if self.work and not self.work.done():
            self.stats["busy"] += 1
            return await self.reply(id, self.rejected("BUSY"))
        self.cancelled = False
        self.request = id
        self.stats["mutationHighWater"] = 1
        self.work = asyncio.create_task(self.call(id, name[8:], args))

    async def serve(self):
        loop = asyncio.get_running_loop()
        self.reader = asyncio.StreamReader(limit=MAX_INPUT)
        transport, _ = await loop.connect_read_pipe(
            lambda: asyncio.StreamReaderProtocol(self.reader), sys.stdin
        )
        self.transport = transport
        for sig in (signal.SIGTERM, signal.SIGINT):
            loop.add_signal_handler(sig, transport.close)
        os.set_blocking(1, False)
        try:
            while not self.failed:
                line = await self.reader.readline()
                if not line.endswith(b"\n"):
                    break
                try:
                    packet = json.loads(
                        line.decode(),
                        object_pairs_hook=unique,
                        parse_constant=invalid_number,
                    )
                except (ValueError, RecursionError):
                    await self.reply(None, error=(-32700, "Parse error"))
                    continue
                await self.dispatch(packet)
        finally:
            transport.close()
            try:
                if self.work:
                    await self.work
            finally:
                await asyncio.to_thread(self.runtime.close)
        if self.failed:
            raise RuntimeError("MCP transport failed")


def serve(recovery=False):
    asyncio.run(Server(Runtime(recovery)).serve())
