"""The public command never forwards arbitrary arguments to Docker."""
import sys


def main(args):
    if args == ["build"]:
        from .container.build import build
        build()
    elif args == ["test", "provenance"]:
        import unittest
        unittest.main(module="harness.tests.test_build", argv=["provenance"], verbosity=2)
    else:
        raise SystemExit("usage: docker-harness.sh build | test provenance")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(str(error))
