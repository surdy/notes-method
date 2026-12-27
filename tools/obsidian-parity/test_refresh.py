"""Tests of refresh.sh with stand-ins for the tools that capture.

    python3 -m unittest discover tools/obsidian-parity
"""

import pathlib
import shutil
import subprocess
import tempfile
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
# Says how it was called, and leaves a capture unless the vault has a file `fail`.
STAND_IN = """#!/usr/bin/env python3
import argparse, pathlib, shutil, sys, time
parser = argparse.ArgumentParser()
for name in ("--out", "--work", "--vault", "--jobs", "--reading-view"):
    parser.add_argument(name)
parser.add_argument("--resume", action="store_true")
parser.add_argument("name", nargs="?")
args = parser.parse_args()
root = pathlib.Path(__file__).resolve().parents[2]
with (root / "calls").open("a") as calls:
    print(pathlib.Path(__file__).name, args.jobs, args.resume, args.work, file=calls)
work, vault = pathlib.Path(args.work), root / (args.name or args.vault)
kept = work / "new-work" if args.name else work
kept.mkdir(parents=True, exist_ok=True)
(kept / "fingerprint.json").write_text("{}")
while (vault / "wait").exists():
    time.sleep(0.01)
(kept / "fingerprint.json").read_text()
if (vault / "fail").exists():
    sys.exit(1)
if not args.name:
    shutil.rmtree(work)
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

    def test_the_state_of_another_vault_stays(self):
        for options, state in (([], "one/new-work"), (["--full"], "full/one")):
            (self.root / "notes/one/fail").touch()
            self.assertEqual(self.refresh(*options, "--work", str(self.work), "notes/one")[0], 1)
            self.assertEqual(self.refresh(*options, "--work", str(self.work), "notes/two")[0], 0)
            self.assertEqual(self.files(), sorted(["refresh", f"{state}/fingerprint.json"]))
            (self.root / "notes/one/fail").unlink()
            self.assertEqual(self.refresh(*options, "--work", str(self.work), "notes/one")[0], 0)
            self.assertFalse(self.work.exists())

    def files(self):
        return sorted(path.relative_to(self.work).as_posix() for path in self.work.rglob("*") if path.is_file())

    def test_only_what_it_made_is_deleted(self):
        (self.root / "notes/one/fail").touch()
        self.refresh("--work", str(self.work), "notes/one")
        for name in ("mine", "one/mine", "two/mine"):
            (self.work / name).parent.mkdir(exist_ok=True)
            (self.work / name).write_text("mine")
        (self.root / "notes/one/fail").unlink()
        # It did not make this folder, which would become the work folder of the other vault.
        self.assertEqual(self.refresh("--work", str(self.work), "notes/two"), (2, []))
        self.assertEqual(self.refresh("--work", str(self.work), "notes/one")[0], 0)
        self.assertEqual(self.files(), ["mine", "one/mine", "refresh", "two/mine"])

    def test_a_file_that_is_only_called_like_its_own_is_left_alone(self):
        self.work.mkdir()
        (self.work / "refresh").write_text("mine")
        self.assertEqual(self.refresh("--work", str(self.work)), (2, []))
        self.assertEqual((self.work / "refresh").read_text(), "mine")

    def test_a_symbolic_link_is_refused(self):
        other = self.root.parent / "other"
        for options, linked in (((), "one"), ((), "one/new"), ((), "one/new-work"), ((), "refresh"), ((), "full"),
                                (("--full",), "full"), (("--full",), "full/one")):
            (self.root / "notes/one/fail").touch()
            self.assertEqual(self.refresh(*options, "--work", str(self.work), "notes/one")[0], 1)
            (self.root / "notes/one/fail").unlink()
            path = self.work / linked
            if path.is_dir():
                shutil.rmtree(path)
            path.unlink(missing_ok=True)
            (other / "new").mkdir(parents=True)
            (other / "new/mine").write_text("mine")
            (other / "empty").touch()
            path.symlink_to(other / "empty" if linked == "refresh" else other)
            # Also if this run is about another vault, since the folder is on the list.
            for vault in ("notes/one", "notes/two"):
                self.assertEqual(self.refresh(*options, "--work", str(self.work), vault), (2, []), linked)
            self.assertEqual({file.relative_to(other).as_posix(): file.read_text() for file in other.rglob("*") if file.is_file()},
                             {"new/mine": "mine", "empty": ""})
            shutil.rmtree(other)
            shutil.rmtree(self.work)

    def test_two_cannot_use_one_folder(self):
        wait = self.root / "notes/two/wait"
        wait.touch()
        slow = subprocess.Popen([self.root / "tools/obsidian-parity/refresh.sh", "--work", self.work, "notes/two"], stderr=subprocess.PIPE, text=True)
        self.addCleanup(slow.communicate)
        self.addCleanup(wait.unlink, missing_ok=True)
        while not (self.work / "two/new-work/fingerprint.json").exists():
            self.assertIsNone(slow.poll())
            time.sleep(0.01)
        before = self.files()
        for vault in ("notes/one", "notes/two"):
            self.assertEqual(self.refresh("--work", str(self.work), vault)[0], 2)
        self.assertEqual(self.files(), before)
        wait.unlink()
        slow.wait()
        self.assertEqual((slow.returncode, self.captured(), self.work.exists()), (0, ["two"], False))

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
