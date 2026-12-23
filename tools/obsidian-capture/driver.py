"""Runs inside the container: start Obsidian, accept the trust prompt, hand the plugin its documents.

Talks to Obsidian over Chromium's --remote-debugging-pipe, so nothing listens on
a port. It uses that pipe to set the window size, press the button a person would
press, and reload the window. The rendering itself is done by the plugin.
"""

import hashlib
import json
import os
import pathlib
import re
import select
import socket
import subprocess
import sys
import time

HOME = pathlib.Path(os.environ["HOME"])
PROFILE = HOME / ".config/obsidian"
OUT = pathlib.Path("/out")
LOG = pathlib.Path("/tmp/obsidian-stdio.log")

CLICK_TRUST = """(() => {
  const button = [...document.querySelectorAll(".modal-container button")]
    .find((b) => b.textContent === "Trust author and enable plugins");
  if (button) button.click();
  return Boolean(button);
})()"""


class Failure(Exception):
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


class Capture:
    def __init__(self, job):
        self.job = job
        self.deadline = time.monotonic() + job["timeout"]
        self.stage = "starting"
        self.obsidian = Obsidian()

    def wait_for(self, stage, condition):
        self.stage = stage
        while True:
            if self.obsidian.process.poll() is not None:
                raise Failure(f"Obsidian exited with status {self.obsidian.process.returncode} while {stage}")
            value = condition()
            if value:
                return value
            if time.monotonic() > self.deadline:
                raise Failure(f"timed out after {self.job['timeout']} s while {stage}")
            time.sleep(0.02)

    def result(self, stage):
        path = OUT / "result.json"
        self.wait_for(stage, path.exists)
        result = json.loads(path.read_text())
        path.unlink()
        if not result["ok"]:
            raise Failure(result["error"])
        return result

    def run(self):
        session = self.wait_for("opening a window", self.obsidian.session)
        width, height = self.job["viewport"]
        self.obsidian.call("Emulation.setDeviceMetricsOverride",
                           {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": False}, session)
        self.wait_for("waiting for the trust prompt", lambda: self.obsidian.evaluate(session, CLICK_TRUST))
        self.result("waiting for the plugin to start")

        # MathJax keeps macros and labels from earlier documents, and other parts of the
        # page may keep state too. A reload gives every document, also the first, a new page.
        documents, common = {}, None
        for document in self.job["documents"]:
            (OUT / "turn.json").write_text(json.dumps({"document": document, "width": self.job["render_width"]}))
            self.obsidian.call("Page.reload", session=session)
            result = self.result(f"rendering {document}")
            documents[document] = {"empty": result.pop("empty")}
            if common not in (None, result):
                raise Failure(f"{document}: the environment changed from {common} to {result}")
            common = result
        if common["environment"]["viewport"] != self.job["viewport"]:
            raise Failure(f"the viewport is {common['environment']['viewport']}, not {self.job['viewport']}")
        return documents, common


def packages_sha256():
    """Identifies the image by its contents: image ids differ between identical builds."""
    listing = subprocess.run(["dpkg-query", "--show", "--showformat=${Package} ${Version} ${Architecture}\n"],
                             check=True, capture_output=True, env={**os.environ, "LC_ALL": "C"}).stdout
    return hashlib.sha256(b"".join(sorted(listing.splitlines(keepends=True)))).hexdigest()


def run(job):
    require_no_network()
    write_profile()
    documents, common = Capture(job).run()

    # The profile must not have picked up a newer payload next to the bundled one.
    loaded = re.findall(r"Loaded main app package (\S+)", (PROFILE / "obsidian.log").read_text())
    if loaded != ["/opt/obsidian/resources/obsidian.asar"] or list(PROFILE.glob("*.asar*")):
        raise Failure(f"Obsidian loaded an unexpected app payload: {loaded}")
    if json.loads((PROFILE / "obsidian.json").read_text()).get("updateDisabled") is not True:
        raise Failure("automatic updates are not turned off")

    installer = re.search(r"\bobsidian/(\S+)", common["userAgent"])
    (OUT / "runtime.json").write_text(json.dumps({
        "obsidian": {
            "app": common["app"],
            "installer": installer and installer.group(1),
            "electron": common["electron"],
            "chrome": common["chrome"],
        },
        "environment": {**common["environment"], "image_packages_sha256": packages_sha256()},
        "documents": documents,
    }))


if __name__ == "__main__":
    try:
        run(json.loads(pathlib.Path("/job/job.json").read_text()))
    except Failure as failure:
        print(f"driver: {failure}", file=sys.stderr)
        if LOG.exists():
            print("--- last output from Obsidian ---\n" + LOG.read_text()[-2000:], file=sys.stderr)
        sys.exit(1)
