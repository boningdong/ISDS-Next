"""The public command never forwards arbitrary arguments to Docker."""

import sys

NATIVE = (
    "isolation",
    "mcp",
    "identity",
    "simulator",
    "interaction",
    "replay",
    "visual",
    "lifecycle",
    "recovery",
    "limits",
)
PORTABLE = ("provenance", "protocol", "cli", "browser", "fault")


def main(args):
    if not __debug__:
        raise RuntimeError("Run with Python assertions enabled")
    if args[:2] == ["test", "hardware"]:
        if args != ["test", "hardware", "--dry-run"]:
            raise SystemExit(
                "Hardware refused: no qualified adapter or live clearance. Only --dry-run is supported."
            )
        from .hardware.rehearsal import dry_run

        return dry_run()
    if args == ["test", "all"]:
        import subprocess

        results = {}
        for suite in (*PORTABLE, "preflight", *NATIVE):
            if suite in NATIVE and (results["preflight"] or results.get("isolation")):
                results[suite] = "BLOCKED"
            else:
                results[suite] = subprocess.run(
                    [sys.executable, "-B", "-m", "harness.command", "test", suite]
                ).returncode
        print(results)
        sys.exit(int(any(results.values())))
    if len(args) == 2 and args[0] == "test":
        if args[1] in NATIVE:
            import asyncio
            from .tests.native import scenario

            return asyncio.run(scenario(args[1]))
        if args[1] in ("browser", "cli"):
            from .tests import portable

            return getattr(portable, args[1])()
        if args[1] == "fault":
            from .tests.fault import test

            return test()
    if args in (["mcp"], ["mcp", "--recovery"]):
        from .mcp.server import serve

        serve(len(args) == 2)
    elif args == ["test", "protocol"]:
        from .tests.protocol import test

        test()
    elif args == ["build"]:
        from .container.build import build

        build()
    elif args == ["test", "image"]:
        from .container.build import verified

        result = verified()
        print(result["image"], result["source"]["head"], result["architecture"])
    elif args == ["test", "preflight"]:
        from .container.connection import Connection
        from .evidence import Evidence

        evidence = Evidence("preflight")
        connection = Connection(evidence, False)
        print(evidence.path)
        try:
            try:
                connection.open(probe_only=True)
            finally:
                connection.close()
        except Exception as exc:
            evidence.finish({"stage": "failed", "reason": str(exc)[:1024]})
            raise
        else:
            evidence.finish("ready")
    elif args == ["test", "provenance"]:
        import unittest

        unittest.main(
            module="harness.tests.test_build", argv=["provenance"], verbosity=2
        )
    else:
        raise SystemExit(
            "usage: docker-harness.sh build | mcp [--recovery] | test {all,image,preflight,"
            + ",".join((*PORTABLE, *NATIVE))
            + "} | test hardware --dry-run"
        )


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(str(error))
