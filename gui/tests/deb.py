"""Check mandatory runtime dependencies in both generated Debian packages."""

import argparse
from pathlib import Path
import re
import subprocess


REQUIRED = {"libgtk-3-0", "libwebkit2gtk-4.1-0", "libusb-1.0-0", "zenity"}


def missing_dependencies(package: Path) -> set[str]:
    depends = subprocess.check_output(
        ["dpkg-deb", "-f", package, "Depends"], text=True
    ).strip()
    print(f"{package}: Depends: {depends}")
    # An alternative such as "zenity | another-helper" cannot guarantee
    # that rfd can spawn the executable by name.
    mandatory = {
        match[1]
        for entry in depends.split(",")
        if (match := re.fullmatch(r"([\w.+-]+)(?:\s*\([^()]+\))?", entry.strip()))
    }
    return REQUIRED - mandatory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("production", type=Path)
    parser.add_argument("offline", type=Path)
    args = parser.parse_args()
    if args.production.samefile(args.offline):
        parser.error("provide separate production and offline-test packages")

    failures = []
    for package in (args.production, args.offline):
        missing = missing_dependencies(package)
        if missing:
            failures.append(f"{package}: missing mandatory {', '.join(sorted(missing))}")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
