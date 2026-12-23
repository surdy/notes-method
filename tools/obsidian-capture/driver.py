"""Runs inside the container: start Obsidian, accept the trust prompt, wait for the plugin.

Talks to Obsidian over Chromium's --remote-debugging-pipe, so nothing listens on
a port. The only thing it does through that pipe is press the button a person
would press; the rendering itself is done by the plugin.
"""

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


def run(timeout):
    require_no_network()
    write_profile()
    deadline = time.monotonic() + timeout
    obsidian = Obsidian()
    stage, session, trusted = "opening a window", None, False
    result_file = OUT / "result.json"
    while not result_file.exists():
        if obsidian.process.poll() is not None:
            raise Failure(f"Obsidian exited with status {obsidian.process.returncode}")
        if time.monotonic() > deadline:
            raise Failure(f"timed out after {timeout} s while {stage}")
        if not session:
            session = obsidian.session()
            stage = "waiting for the trust prompt"
        elif not trusted:
            trusted = obsidian.evaluate(session, CLICK_TRUST)
            if trusted:
                stage = "rendering"
        time.sleep(0.05)

    result = json.loads(result_file.read_text())
    result_file.unlink()
    if not result["ok"]:
        raise Failure(result["error"])

    # The profile must not have picked up a newer payload next to the bundled one.
    loaded = re.findall(r"Loaded main app package (\S+)", (PROFILE / "obsidian.log").read_text())
    if loaded != ["/opt/obsidian/resources/obsidian.asar"] or list(PROFILE.glob("*.asar*")):
        raise Failure(f"Obsidian loaded an unexpected app payload: {loaded}")

    installer = re.search(r"\bobsidian/(\S+)", result["userAgent"])
    (OUT / "runtime.json").write_text(json.dumps({
        "app": result["app"],
        "installer": installer and installer.group(1),
        "electron": result["electron"],
        "chrome": result["chrome"],
    }))


if __name__ == "__main__":
    try:
        run(json.loads(pathlib.Path("/job/job.json").read_text())["timeout"])
    except Failure as failure:
        print(f"driver: {failure}", file=sys.stderr)
        if LOG.exists():
            print("--- last output from Obsidian ---\n" + LOG.read_text()[-2000:], file=sys.stderr)
        sys.exit(1)
