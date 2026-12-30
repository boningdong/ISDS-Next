import unittest
from unittest.mock import patch
from ..container.build import allowed, image_record


class Inputs(unittest.TestCase):
    def test_debian_dependencies_come_from_desktop_config(self):
        import json
        import shlex
        from ..evidence import ROOT

        config = json.loads((ROOT / "gui/src-tauri/tauri.conf.json").read_text())
        depends = config["bundle"]["linux"]["deb"]["depends"]
        self.assertIn("libusb-1.0-0", depends)
        self.assertIn("zenity", depends)

        dockerfile = (ROOT / "harness/container/Dockerfile").read_text()
        (command,) = (
            line
            for line in dockerfile.replace("\\\n", " ").splitlines()
            if "npm run tauri -- build" in line
        )
        args = shlex.split(command)
        self.assertIn("desktop-harness", args)
        self.assertIn("deb", args)
        for arg in args:
            self.assertNotIn(arg.split("=")[0], ("-c", "--config"))

    def test_debian_proof_requires_mandatory_zenity(self):
        import shlex
        import subprocess
        from ..evidence import ROOT

        dockerfile = (ROOT / "harness/container/Dockerfile").read_text()
        (line,) = (
            line
            for line in dockerfile.splitlines()
            if "grep " in line and "/proof/depends" in line
        )
        grep, flags, pattern, path = shlex.split(line.split(";")[0])
        self.assertEqual((grep, flags, path), ("grep", "-Eq", "/proof/depends"))
        for entry, status in (
            ("zenity", 0),
            ("zenity (>= 3.0)", 0),
            ("zenity-common", 1),
            ("zenity | other", 1),
            ("other | zenity", 1),
            ("other", 1),
        ):
            result = subprocess.run(
                ["grep", "-Eq", pattern],
                input=f"libusb-1.0-0, {entry}, libgtk-3-0\n",
                text=True,
            )
            self.assertEqual(result.returncode, status, entry)

    def test_adjacent_startup_reports(self):
        import os
        from types import SimpleNamespace
        from ..native.application import Application

        app = Application.__new__(Application)
        app.buffer = bytearray()
        read, write = os.pipe()
        with os.fdopen(read, "rb") as reader, os.fdopen(write, "wb") as writer:
            app.process = SimpleNamespace(stdout=reader)
            writer.write(b"sandbox:disabled\nbundled:ready\n")
            writer.flush()
            self.assertEqual(app.line(1), b"sandbox:disabled")
            self.assertEqual(app.line(1), b"bundled:ready")

    def test_archive_inventory(self):
        import io
        import tarfile
        from ..container.build import snapshot

        expected = [
            "Cargo.lock",
            "gui/src-tauri/icons/128x128@2x.png",
            "gui/public/OFL.txt",
        ]
        names = expected + [
            folder + "/" + name
            for folder in (
                "gui/src-tauri/icons",
                "gui/public",
                "gui/src",
                "harness/tests",
            )
            for name in (
                "private.isds",
                "private.pem",
                "user.log",
                "id_rsa",
                "private.txt",
                "other.png",
            )
        ]
        tree = b"".join(
            f"100644 blob {i}\t{name}\0".encode() for i, name in enumerate(names)
        )

        def git(_, cmd, *args, data=None):
            if cmd == "cat-file":
                self.assertEqual(data, b"0\n1\n2\n")
                return b"".join(i + b" blob 1\nx\n" for i in data.splitlines())
            return {"status": b"", "rev-parse": b"ref", "ls-tree": tree}[cmd]

        with patch("harness.container.build.run", side_effect=git):
            archive, metadata = snapshot()
        with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
            self.assertEqual(tar.getnames(), expected)
        self.assertEqual(list(metadata["files"]), expected)
        from ..evidence import digest

        self.assertEqual(metadata["files"], dict.fromkeys(expected, digest(b"x")))
        tree += b"120000 blob 999\tgui/public/OFL.txt\0"
        with (
            patch("harness.container.build.run", side_effect=git),
            self.assertRaises(ValueError),
        ):
            snapshot()

    def test_verified_build_reuses_exact_commit_and_refuses_drift(self):
        import json
        import tempfile
        from pathlib import Path
        from ..container.build import build, verified

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = {"head": "first", "archive": "identical"}
            saved = {"image": "sha256:" + "2" * 64, "source": source}
            (root / "current.json").write_text(json.dumps(saved))
            with (
                patch("harness.container.build.output", return_value=root),
                patch(
                    "harness.container.build.snapshot", return_value=(b"", source)
                ) as snap,
                patch("harness.container.build.image_record", return_value=saved),
                patch("harness.container.build.subprocess.run") as invocation,
            ):
                build()
                invocation.assert_not_called()
                snap.return_value = (b"", dict(source, head="second"))
                with self.assertRaisesRegex(RuntimeError, "Stale build"):
                    verified()

    def test_accessibility_startup_does_not_replace_the_probe(self):
        from unittest.mock import Mock
        from ..container.connection import Connection
        import json

        connection = Connection(Mock(), False)
        banner = b"SpiRegistry daemon is running with well-known name - org.a11y.atspi.Registry\n"
        connection.buffer.extend(banner + b'{"checks":{"webkit":"denied"}}\n')
        self.assertEqual(connection.read(1)["checks"]["webkit"], "denied")
        connection.evidence.save.assert_called_once()
        connection.buffer.extend(b"alien diagnostic\n")
        with self.assertRaises(json.JSONDecodeError):
            connection.read(1)

    def test_owner_is_data(self):
        from ..container.build import owner_label

        with patch.dict("os.environ", ISDS_HARNESS_OWNER="desktop-harness"):
            self.assertEqual(
                owner_label(), ["--label", "agent-workflow.owner=desktop-harness"]
            )
        with patch.dict("os.environ", ISDS_HARNESS_OWNER="--network=host"):
            with self.assertRaises(ValueError):
                owner_label()

    def test_pixels(self):
        from ..native.display import point

        node = {"bounds": [10, 20, 40, 12]}
        self.assertEqual(point(node, 0.5, 0.5, 2), (60, 52))
        with self.assertRaises(RuntimeError):
            point(node, 1, 0, 1)

    def test_defaults_require_render_and_docker_boundary(self):
        from ..container.preflight import ready, defaults
        from ..evidence import ROOT

        results = dict.fromkeys("payload boundary fonts accessibility".split(), "ok")
        results.update(
            namespaces=dict.fromkeys(("pid", "ipc", "net", "mnt"), "private"),
            webkit=dict(
                source="probe",
                version="2.50",
                pid=2,
                child=4,
                rendered=True,
                sandbox="enabled",
            ),
        )
        for status in ("enabled", "disabled", "unknown"):
            report = dict(
                results["webkit"],
                sandbox=status,
                reason="API unavailable" if status == "unknown" else None,
            )
            self.assertTrue(ready(dict(results, webkit=report, namespace="EPERM")))
            for bad in (
                dict(rendered=False),
                dict(child=None),
                dict(source="application"),
            ):
                self.assertFalse(ready(dict(results, webkit={**report, **bad})))
        self.assertFalse(defaults(["WEBKIT_FORCE_SANDBOX"]))
        self.assertFalse(defaults(["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"]))
        self.assertNotIn("SANDBOX", (ROOT / "harness/container/Dockerfile").read_text())
        self.assertNotIn(
            "set_sandbox_enabled", (ROOT / "gui/src-tauri/src/harness.rs").read_text()
        )
        for name in results:
            for failure in ["EPERM", "timeout", "sandbox flag only"]:
                self.assertFalse(ready({**results, name: failure}))
        self.assertFalse(ready({}))

    def test_allowed(self):
        for path in [
            "Cargo.lock",
            "gui/src-tauri/src/main.rs",
            "harness/container/Dockerfile",
        ]:
            self.assertTrue(allowed(path, "100644"))
            self.assertFalse(allowed(path, "120000"))
        for path in [
            "gui/.env",
            ".git/config",
            "gui/src/../secret.ts",
            "gui/node_modules/a.js",
            "gui/src/.private/x.ts",
            "cli/test.isds",
            "target/main.rs",
            "harness/log.txt",
        ]:
            self.assertFalse(allowed(path, "100644"))

    def test_stale_image(self):
        image = "sha256:" + "1" * 64
        with patch("harness.container.build.run", return_value=b"[]"):
            with self.assertRaises(ValueError):
                image_record("latest", {})
        with patch(
            "harness.container.build.run", return_value=b'[{"Id":"other","Config":{}}]'
        ):
            with self.assertRaises(RuntimeError):
                image_record(image, {"archive": "changed"})
