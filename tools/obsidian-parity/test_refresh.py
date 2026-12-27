"""Tests of refresh.sh with stand-ins for the tools that capture.

    python3 -m unittest discover tools/obsidian-parity
"""

import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
# Says how it was called, and leaves a capture unless the vault has a file `fail`.
STAND_IN = """#!/usr/bin/env python3
import argparse, pathlib, sys
parser = argparse.ArgumentParser()
for name in ("--out", "--work", "--vault", "--jobs", "--reading-view"):
    parser.add_argument(name)
parser.add_argument("--resume", action="store_true")
parser.add_argument("name", nargs="?")
args = parser.parse_args()
root = pathlib.Path(__file__).resolve().parents[2]
with (root / "calls").open("a") as calls:
    print(pathlib.Path(__file__).name, args.jobs, args.resume, args.work, file=calls)
work = pathlib.Path(args.work)
work.mkdir(parents=True, exist_ok=True)
(work / "fingerprint.json").write_text("{}")
if (root / (args.name or args.vault) / "fail").exists():
    sys.exit(1)
pathlib.Path(args.out).mkdir()
(pathlib.Path(args.out) / "capture.json").write_text("new")
"""


class Refresh(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name).resolve() / "repo"
        self.work = self.root.parent / "work"
        for tool in ("obsidian-parity/partial.py", "obsidian-capture/capture.py"):
            path = self.root / "tools" / tool
            path.parent.mkdir(parents=True)
            path.write_text(STAND_IN)
            path.chmod(0o755)
        shutil.copy(HERE / "refresh.sh", self.root / "tools/obsidian-parity")
        self.fixtures = self.root / "test-fixtures/obsidian-parity"
        self.fixtures.mkdir(parents=True)
        (self.fixtures / "vaults.txt").write_text("notes/one\nnotes/two\n")
        for name in ("one", "two"):
            (self.root / "notes" / name).mkdir(parents=True)

    def refresh(self, *arguments):
        done = subprocess.run([self.root / "tools/obsidian-parity/refresh.sh", *arguments], capture_output=True, text=True)
        calls = self.root / "calls"
        said = calls.read_text().splitlines() if calls.exists() else []
        calls.unlink(missing_ok=True)
        return done.returncode, said

    def captured(self):
        return sorted(path.name for path in (self.fixtures / "captures").iterdir())

    def test_the_options_are_passed_on(self):
        for options, tool in (([], "partial.py"), (["--full"], "capture.py")):
            work = self.work / ("full/one" if options else "one")
            code, calls = self.refresh(*options, "--jobs", "3", "--work", str(self.work), "notes/one")
            self.assertEqual((code, calls), (0, [f"{tool} 3 False {work}"]))
            self.assertEqual(self.captured(), ["one"])
            self.assertFalse(self.work.exists())

    def test_without_them_nothing_is_left(self):
        code, calls = self.refresh()
        self.assertEqual((code, len(calls)), (0, 2))
        self.assertIn(" None False ", calls[0])
        self.assertEqual(self.captured(), ["one", "two"])
        self.assertEqual(sorted(path.name for path in self.fixtures.iterdir()), ["captures", "vaults.txt"])

    def test_what_is_done_is_kept_after_a_failure(self):
        (self.root / "notes/two/fail").touch()
        self.assertEqual(self.refresh("--full", "--work", str(self.work))[0], 1)
        self.assertEqual(self.captured(), [])
        (self.root / "notes/two/fail").unlink()
        code, calls = self.refresh("--full", "--work", str(self.work), "notes/two")
        self.assertEqual((code, calls), (0, [f"capture.py None True {self.work / 'full/two'}"]))
        self.assertFalse(self.work.exists())

    def test_a_folder_with_something_else_is_left_alone(self):
        self.work.mkdir()
        (self.work / "mine").write_text("mine")
        self.assertEqual(self.refresh("--work", str(self.work)), (2, []))
        self.assertEqual((self.work / "mine").read_text(), "mine")

    def test_the_work_is_apart_from_captures_and_vaults(self):
        captures = self.fixtures / "captures"
        (self.root.parent / "link").symlink_to(captures)
        before = sorted(self.root.rglob("*"))
        for work in (captures, captures / "one", captures / "one/work", self.fixtures, self.root, self.root / "notes", self.root / "notes/one",
                     self.root / "notes/two/work", self.root.parent / "link", captures / "../captures", "/"):
            self.assertEqual(self.refresh("--work", str(work), "notes/one"), (2, []), work)
            self.assertEqual(sorted(self.root.rglob("*")), before)
        self.refresh()
        self.assertEqual(self.refresh("--work", str(captures)), (2, []))
        self.assertEqual(self.captured(), ["one", "two"])
        # A name that only begins in the same way is another folder.
        self.assertEqual(self.refresh("--work", str(self.root / "notes/one-work"), "notes/one")[0], 0)

    def test_what_it_does_not_know_is_refused(self):
        for arguments in (["--jobs"], ["--work"], ["--other"], ["notes/three"]):
            code, calls = self.refresh(*arguments)
            self.assertNotEqual(code, 0)
            self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
