"""Independent source and player checks without a Linux WebKit dependency."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
from ..evidence import Evidence, ROOT
from ..recordings import generated, verify_simulator


def fixture():
    root = Path(os.environ.get("ISDS_FIXTURE_ROOT", tempfile.gettempdir())).resolve()
    if len(os.fsencode(root)) + 44 >= 104:
        raise ValueError(
            "Set ISDS_FIXTURE_ROOT to a short trusted directory for Unix sockets"
        )
    return tempfile.TemporaryDirectory(prefix="isds-test-", dir=root)


def prepare(home):
    (home / "isds-offline.fixture").touch()
    (home / "fixture.isds").write_bytes(generated())
    return dict(
        HOME=str(home),
        TMPDIR=str(home),
        PATH=os.environ["PATH"],
        LANG="en_US.UTF-8",
        CARGO_TARGET_DIR=str(
            Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target")).resolve()
        ),
    )


def browser():
    # Resolve version-manager shims before switching to the empty fixture home.
    node = subprocess.check_output(
        ["node", "-p", "process.execPath"], text=True
    ).strip()
    evidence = Evidence("browser")
    print("browser", evidence.path, flush=True)
    with fixture() as path:
        env = prepare(Path(path))
        script = ROOT / "harness/tests/browser.mjs"
        subprocess.run(
            [node, str(script), str(evidence.path)],
            cwd=ROOT / "gui",
            env=env,
            timeout=100,
            check=True,
        )
    from .visual import spectrum
    from PIL import Image

    bounds = evidence.path / "spectrum.json.raw"
    spectrum(
        Image.open(evidence.path / "spectrum.raw").convert("RGB"),
        dict(bounds=json.loads(bounds.read_bytes())),
    )
    evidence.save("spectrum.json", bounds.read_bytes())
    bounds.unlink()
    for name in ("scope", "settings", "replay", "plot-760", "plot-390", "spectrum"):
        file = evidence.path / (name + ".raw")
        evidence.save(name + ".png", file.read_bytes())
        file.unlink()
    evidence.finish("browser only")


def cli():
    evidence = Evidence("cli")
    print("cli", evidence.path, flush=True)
    with fixture() as path:
        home = Path(path)
        env = prepare(home)
        binary = Path(env["CARGO_TARGET_DIR"]) / "debug/isds"

        def call(cmd, *args, ok=True, label=None):
            process = subprocess.run(
                [binary, cmd, *args, "--json"],
                cwd=home,
                env=env,
                timeout=10,
                capture_output=True,
            )
            packet = json.loads(process.stdout)
            evidence.report(label or cmd, packet)
            assert (process.returncode == 0) == packet["ok"] == ok, packet.get("error")
            return packet["result" if ok else "error"]

        capture = call("capture", "--simulate", "--samples", "1600")
        assert capture["capture_id"]["origin"] == "simulated"
        call("measure", "--simulate", "--samples", "16000", "--channel", "1")
        call("configure", "--simulate", "--rate", "123", "--samples", "1600", ok=False)
        call(
            "record",
            "--simulate",
            "--output",
            "sample.isds",
            "--frames",
            "3",
            "--samples",
            "16000",
        )
        data = (home / "sample.isds").read_bytes()
        assert verify_simulator(data)["frames"] == 3
        from ..native.application import Application

        app = Application.__new__(Application)
        app.home = home
        captures = home / "captures"
        captures.mkdir()
        for rate in (1, 4, 8, 16, 48):
            file = captures / f"{rate}.isds"
            call(
                "record",
                "--simulate",
                "--output",
                str(file),
                "--rate",
                str(rate * 1000000),
                "--frames",
                "2",
                "--samples",
                "16000",
                label=f"record-{rate}",
            )
            assert (
                call("replay", "--input", str(file), label=f"replay-{rate}")["frames"]
                == "2"
            )
        (captures / "bad.isds").write_bytes(data[:-2])
        results = app.recordings()
        assert (
            len(results) == 6 and results[-1]["error"] == "UNSUPPORTED_OR_INVALID_CLIP"
        )
        assert sorted(
            item["rates"][0] for item in results[:-1] if item["frames"] == 2
        ) == [1000000, 4000000, 8000000, 16000000, 48000000]
        evidence.report("diagnostics", results)
        for bad in (data[:-1], data[:100] + b"\xff" + data[101:], data + b"x"):
            try:
                verify_simulator(bad)
            except ValueError:
                continue
            raise AssertionError("Damaged recording accepted")
        replay = call(
            "replay", "--input", "fixture.isds", "--measure", "--channel", "1"
        )
        assert abs(replay["measurement"]["pulse"]["frequency_hz"] - 2500) < 1
        assert replay["frames"] == "4"
        import runpy

        runpy.run_path(str(ROOT / "cli/tests/mcp/stdio.py"))["invalid"](
            binary, str(home)
        )
    evidence.finish("simulator")
