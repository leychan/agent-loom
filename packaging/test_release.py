import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


RELEASE_SCRIPT = Path(__file__).with_name("release.py")
VERSION = json.loads((RELEASE_SCRIPT.parents[1] / "package.json").read_text(encoding="utf-8"))["version"]
MARKER = b"<!-- agent-loom:macos-notice -->"


class ReleaseTests(unittest.TestCase):
    def run_release(self, *args, check=True):
        return subprocess.run(
            [sys.executable, str(RELEASE_SCRIPT), *args],
            check=check,
            capture_output=True,
        )

    def test_verify_matching_version(self):
        result = self.run_release("verify-version", VERSION)
        self.assertIn(b"matches all four manifests", result.stdout)

    def test_verify_mismatched_version(self):
        wrong_version = "0.0.0" if VERSION != "0.0.0" else "1.0.0"
        result = self.run_release("verify-version", wrong_version, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"requires matching versions", result.stderr)

    def test_ad_hoc_notes(self):
        result = self.run_release("render-release-notes")
        for text in (MARKER, b"xattr -cr", b"codesign --verify", b"aarch64", b"x86_64"):
            with self.subTest(text=text):
                self.assertIn(text, result.stdout)

    def test_notarized_notes(self):
        result = self.run_release("render-release-notes", "--notarized")
        self.assertIn(MARKER, result.stdout)
        self.assertIn(b"notarized by Apple", result.stdout)
        self.assertIn("通过 Apple 公证".encode("utf-8"), result.stdout)
        self.assertNotIn(b"xattr -cr", result.stdout)

    def test_merge_existing_body(self):
        notes = self.run_release("render-release-notes").stdout
        body = b"## Changes\r\n\r\n- Fix an issue"
        already_marked = MARKER + b"\r\n## Custom notes\r\n  "
        with tempfile.TemporaryDirectory() as tmpdir:
            existing_file = Path(tmpdir) / "existing.md"
            output_file = Path(tmpdir) / "output.md"
            for existing, expected in (
                (body, notes + b"\n" + body),
                (already_marked, already_marked),
                (b"", notes),
            ):
                with self.subTest(existing=existing):
                    existing_file.write_bytes(existing)
                    result = self.run_release(
                        "render-release-notes",
                        "--existing-body-file", str(existing_file),
                        "--output", str(output_file),
                    )
                    self.assertEqual(result.stdout, b"")
                    self.assertEqual(output_file.read_bytes(), expected)


if __name__ == "__main__":
    unittest.main()
