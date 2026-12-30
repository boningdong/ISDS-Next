import unittest
from unittest.mock import patch
from ..container.build import allowed, image_record


class Inputs(unittest.TestCase):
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

    def test_sandbox_requires_every_probe(self):
        from ..container.preflight import ready

        results = dict.fromkeys(
            "payload namespace bubblewrap proxy fonts accessibility webkit".split(),
            "ok",
        )
        self.assertTrue(ready(results))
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
