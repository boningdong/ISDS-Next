"""The public command never forwards arbitrary arguments to Docker."""

import sys


def main(args):
    if args in (["mcp"], ["mcp", "--recovery"]):
        from .mcp.server import serve

        serve(len(args) == 2)
    elif args == ["test", "protocol"]:
        from .tests.protocol import test

        test()
    elif args == ["build"]:
        from .container.build import build

        build()
    elif args == ["test", "preflight"]:
        from .container.connection import Connection
        from .evidence import Evidence

        evidence = Evidence("preflight")
        connection = Connection(evidence, False)
        print(evidence.path)
        try:
            connection.open(probe_only=True)
        finally:
            connection.close()
        evidence.finish("ready")
    elif args == ["test", "provenance"]:
        import unittest

        unittest.main(
            module="harness.tests.test_build", argv=["provenance"], verbosity=2
        )
    else:
        raise SystemExit("usage: docker-harness.sh build | test provenance")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(str(error))
