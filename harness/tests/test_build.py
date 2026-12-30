import unittest
from unittest.mock import patch
from ..container.build import allowed, image_record


class Inputs(unittest.TestCase):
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
