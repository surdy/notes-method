"""Runs inside the container: start Obsidian for each capture, accept the trust prompt, wait for the plugin.

Talks to Obsidian over Chromium's --remote-debugging-pipe, so nothing listens on
a port. It uses that pipe to set the window size and to press the button a person
would press. The rendering itself is done by the plugin.
"""

import contextlib
import hashlib
import json
import os
import pathlib
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import time

HOME = pathlib.Path(os.environ["HOME"])
PROFILE = HOME / ".config/obsidian"
OUT = pathlib.Path("/out")
VAULT_CONFIG = pathlib.Path("/vault/.obsidian")
# Untouched copy of what capture.py prepared; Obsidian rewrites its settings files.
CONFIG = pathlib.Path("/tmp/vault-config")
LOG = pathlib.Path("/tmp/obsidian-stdio.log")
# Tells capture.py why this failed.
FAILURE = "failure.txt"
# What became of each launch, for capture.py to collect while this goes on.
OUTCOMES = "outcomes"
# When capture.py makes this file, no further launch is begun.
PAUSE = pathlib.Path("/job/pause")

CLICK_TRUST = """(() => {
  const button = [...document.querySelectorAll(".modal-container button")]
    .find((b) => b.textContent === "Trust author and enable plugins");
  if (button) button.click();
  return Boolean(button);
})()"""


# When this many different documents in a row use up their limit, it is not their fault.
# Launches do not count: one container can be given little else than the same few bad ones.
GIVE_UP_AFTER = 10


class Failure(Exception):
    pass


class TimedOut(Failure):
    pass


def require_no_network():
    interfaces = sorted(name for _, name in socket.if_nameindex())
    if interfaces != ["lo"]:
        raise Failure(f"network is not blocked: interfaces {interfaces}")


def write_profile():
    PROFILE.mkdir(parents=True)
    (PROFILE / "obsidian.json").write_text(json.dumps({
        "vaults": {"0000000000000001": {"path": "/vault", "ts": 0, "open": True}},
        "updateDisabled": True,
    }))


class Obsidian:
    def __init__(self):
        # Chromium reads commands on fd 3 and answers on fd 4.
        to_child, self.write_fd = os.pipe()
        self.read_fd, from_child = os.pipe()
        self.process = subprocess.Popen(
            ["sh", "-c", f'exec "$@" 3<&{to_child} 4>&{from_child}', "sh",
             "/opt/obsidian/obsidian", "--ozone-platform=headless", "--remote-debugging-pipe"],
            pass_fds=(to_child, from_child), stdout=LOG.open("w"), stderr=subprocess.STDOUT)
        os.close(to_child)
        os.close(from_child)
        self.buffer = b""
        self.last_id = 0

    def close(self):
        os.close(self.write_fd)
        os.close(self.read_fd)

    def call(self, method, params=None, session=None, timeout=10):
        self.last_id += 1
        message = {"id": self.last_id, "method": method, "params": params or {}}
        if session:
            message["sessionId"] = session
        os.write(self.write_fd, json.dumps(message).encode() + b"\0")
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            while b"\0" in self.buffer:
                raw, self.buffer = self.buffer.split(b"\0", 1)
                reply = json.loads(raw)
                if reply.get("id") == self.last_id:
                    return reply.get("result", {})
            if select.select([self.read_fd], [], [], 0.2)[0]:
                chunk = os.read(self.read_fd, 1 << 16)
                if not chunk:
                    raise Failure("Obsidian closed the debugging pipe")
                self.buffer += chunk
        raise Failure(f"no answer from Obsidian to {method}")

    def session(self):
        for target in self.call("Target.getTargets").get("targetInfos", []):
            if target["type"] == "page":
                return self.call("Target.attachToTarget",
                                 {"targetId": target["targetId"], "flatten": True}).get("sessionId")
        return None

    def evaluate(self, session, expression):
        reply = self.call("Runtime.evaluate", {"expression": expression, "returnByValue": True}, session)
        return reply.get("result", {}).get("value")


def wait_for(obsidian, stage, deadline, condition):
    while True:
        value = condition()
        if value:
            return value
        if obsidian.process.poll() is not None:
            raise Failure(f"Obsidian exited with status {obsidian.process.returncode} while {stage}")
        if time.monotonic() > deadline:
            raise TimedOut(f"timed out while {stage}")
        time.sleep(0.02)


def end_all_processes():
    """This script is process 1, so it can signal everything else and is handed every orphan."""
    with contextlib.suppress(ProcessLookupError):
        os.kill(-1, signal.SIGKILL)
    with contextlib.suppress(ChildProcessError):
        while True:
            os.waitpid(-1, 0)


def capture(turn, job, deadline):
    """Capture one document in an Obsidian that has never seen another. Returns what became
    of the document and Obsidian's description of itself.

    Once the plugin has started on the document, whatever goes wrong is an `error` of
    that document. Before that it is a failure of the whole run.

    MathJax keeps macros and labels from earlier documents. Reloading the window clears
    those, but it can also cut off Obsidian while it rewrites its settings files, and the
    next page then starts with an empty one. So start over completely.
    """
    shutil.rmtree(HOME, ignore_errors=True)
    shutil.rmtree(VAULT_CONFIG, ignore_errors=True)
    shutil.copytree(CONFIG, VAULT_CONFIG)
    (VAULT_CONFIG / "app.json").write_text(json.dumps(turn["settings"]))
    write_profile()
    (OUT / "turn.json").write_text(json.dumps({**turn, "width": job["render_width"]}))
    path, begun = OUT / "result.json", OUT / "begun"
    path.unlink(missing_ok=True)
    begun.unlink(missing_ok=True)
    what = turn["output"]
    run_deadline, deadline = deadline, min(deadline, time.monotonic() + job["launch_seconds"])

    obsidian = Obsidian()
    try:
        session = wait_for(obsidian, f"opening a window for {what}", deadline, obsidian.session)
        width, height = job["viewport"]
        obsidian.call("Emulation.setDeviceMetricsOverride",
                      {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": False}, session)
        wait_for(obsidian, f"waiting for the trust prompt for {what}", deadline,
                 lambda: obsidian.evaluate(session, CLICK_TRUST))
        wait_for(obsidian, f"preparing {what}", deadline, lambda: begun.exists() or path.exists())
        try:
            wait_for(obsidian, f"rendering {what}", deadline, path.exists)
        except Failure as failure:
            if time.monotonic() > run_deadline:
                raise
            return {"error": str(failure), "timed_out": isinstance(failure, TimedOut)}, None
    finally:
        end_all_processes()
        obsidian.close()
    result = json.loads(path.read_text())
    if "failure" in result:
        raise Failure(f"{what}: {result['failure']}")
    environment = result["common"]["environment"]
    if environment["viewport"] != job["viewport"]:
        raise Failure(f"the viewport is {environment['viewport']}, not {job['viewport']}")
    check_profile()
    return result["outcome"], result["common"]


def check_profile():
    # The profile must not have picked up a newer payload next to the bundled one.
    loaded = re.findall(r"Loaded main app package (\S+)", (PROFILE / "obsidian.log").read_text())
    if loaded != ["/opt/obsidian/resources/obsidian.asar"] or list(PROFILE.glob("*.asar*")):
        raise Failure(f"Obsidian loaded an unexpected app payload: {loaded}")
    if json.loads((PROFILE / "obsidian.json").read_text()).get("updateDisabled") is not True:
        raise Failure("automatic updates are not turned off")


def packages_sha256():
    """Identifies the image by its contents: image ids differ between identical builds."""
    listing = subprocess.run(["dpkg-query", "--show", "--showformat=${Package} ${Version} ${Architecture}\n"],
                             check=True, capture_output=True, env={**os.environ, "LC_ALL": "C"}).stdout
    return hashlib.sha256(b"".join(sorted(listing.splitlines(keepends=True)))).hexdigest()


def run_turns(job, deadline, save):
    """Calls `save` with the number of each turn, what became of it, and Obsidian's description of
    itself, if it gave one. Launches that timed out are held back until it is known that they
    do not end the run, because what is saved counts, also when a later run goes on from there."""
    common, timed_out, held_back = None, set(), []
    for number, turn in enumerate(job["turns"]):
        if PAUSE.exists():
            break
        outcome, described = capture(turn, job, deadline)
        timed_out = timed_out | {turn["document"]} if outcome.pop("timed_out", False) else set()
        if len(timed_out) == GIVE_UP_AFTER:
            raise Failure(f"{GIVE_UP_AFTER} different documents in a row timed out, "
                          f"the last while capturing {turn['output']}")
        if described and common not in (None, described):
            raise Failure(f"{turn['output']}: the environment changed from {common} to {described}")
        common = described or common
        held_back.append((number, {"output": turn["output"], **outcome}, described))
        if not timed_out:
            save_all(held_back, save)
    save_all(held_back, save)


def save_all(held_back, save):
    for entry in held_back:
        save(*entry)
    held_back.clear()


def describe(common, packages):
    installer = re.search(r"\bobsidian/(\S+)", common["userAgent"])
    return {
        "obsidian": {
            "app": common["app"],
            "installer": installer and installer.group(1),
            "electron": common["electron"],
            "chrome": common["chrome"],
        },
        "environment": {**common["environment"], "image_packages_sha256": packages},
    }


def run(job):
    require_no_network()
    shutil.copytree(VAULT_CONFIG, CONFIG)
    packages = packages_sha256()

    def save(number, outcome, common):
        """The page is there already. This appears in one step, and says that both are complete."""
        path = OUT / OUTCOMES / f"{number}.json"
        partial = path.with_suffix(".tmp")
        partial.write_text(json.dumps({"outcome": outcome, "runtime": common and describe(common, packages)}))
        partial.rename(path)

    run_turns(job, time.monotonic() + job["timeout"], save)


def main():
    try:
        run(json.loads(pathlib.Path("/job/job.json").read_text()))
    except Failure as failure:
        (OUT / FAILURE).write_text(str(failure), errors="backslashreplace")
        print(f"driver: {failure}", file=sys.stderr)
        if LOG.exists():
            print("--- last output from Obsidian ---\n" + LOG.read_text()[-2000:], file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
