"""Behaves like `podman`, as far as capture.py uses it. test_capture.py puts it on PATH.

FAKE_MODE picks what goes wrong. Where that concerns one document it is a.md. After as many
launches as they say, FAKE_CRASH_AT ends the container and FAKE_WAIT_AT waits for the pause.
"""

import json
import os
import pathlib
import sys
import time
import uuid

args, mode = sys.argv[1:], os.environ.get("FAKE_MODE", "ok")
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps(args) + "\n")
if args[0] != "run":
    sys.exit(0)
mounts = {a.split(":")[1]: pathlib.Path(a.split(":")[0]) for a in args if a.count(":/") == 1}
first_worker = mounts["/out"].parent.name == "worker-0"
if mode == "hang" or mode == "crash-one" and not first_worker:
    time.sleep(60)
if mode == "crash-explained":
    (mounts["/out"] / "failure.txt").write_text("a.html: Error: it broke\n    at capture (plugin)")
if mode.startswith("crash"):
    sys.exit(3)
vault = mounts["/vault"]
with open(os.environ["FAKE_LOG"] + ".vault", "w") as seen:
    json.dump({str(p.relative_to(vault)): [p.stat().st_mtime, p.read_text() if p.is_file() else None]
               for p in vault.rglob("*")}, seen)
job = json.loads((mounts["/job"] / "job.json").read_text())
with open(os.environ["FAKE_LOG"] + ".job", "w") as log:
    log.write(json.dumps({key: value for key, value in job.items() if key != "turns"}))
with open(os.environ["FAKE_LOG"] + ".turns", "a") as log:
    log.write("".join(json.dumps(turn) + "\n" for turn in job["turns"]))
out = mounts["/out"]
version = os.environ["FAKE_VERSION"]


def metadata_report(turn):
    folder = out / turn["output"]
    for note in vault.rglob("*.md"):
        path = note.relative_to(vault)
        if mode == "metadata-missing" and path.name == "a.md":
            continue
        (folder / path).parent.mkdir(parents=True, exist_ok=True)
        text = "{}" + (turn["round"] if mode == "metadata-unstable" and path.name == "a.md" else "")
        (folder / path).with_suffix(".json").write_text(text)
    return {"output": turn["output"], "errors": {"a.md": "odd value"} if mode == "metadata-error" else {},
            "strict_line_breaks": [turn["settings"]["strictLineBreaks"]] * 2}


def turn_report(turn):
    if turn["capture"] == "metadata":
        return metadata_report(turn)
    doc, bad = turn["document"], turn["document"] == "a.md"
    strict = turn["settings"]["strictLineBreaks"] and mode != "setting-ignored"
    # The last digit tells the test which round it is looking at.
    vault_id, suffix = uuid.uuid4().hex + turn["round"], uuid.uuid4().hex[:16]
    controls = [strict and mode != "setting-late", strict and mode != "setting-lost"]
    outcome = {"output": turn["output"], "empty": False, "strict_line_breaks": controls, "vault_id": vault_id}
    if mode == "all-error" or bad and (mode == "error" or mode == "error-once" and turn["round"] == "2"):
        return {"output": turn["output"], "error": "it broke"}
    if bad and turn["capture"] == "reading-view" and mode == "reading-view-error":
        return {"output": turn["output"], "error": "it broke"}
    html = "<p>%s strict=%s" % (doc, strict)
    if doc == "a.md":
        html += ' <img src="app://%s/vault/pic.png?1"><li data-footnote-id="fn-1-%s"></li><a href="#fn-1-%s">' % (
            vault_id, suffix, suffix)
        html += '<linearGradient id="pele-%s-1-sankey-x"><path stroke="url(#pele-%s-1-sankey-x)">' % (
            suffix[:5], suffix[:5])
        html += '<canvas aria-hidden="true" width="%d" height="%d" ' % (
            int(turn["round"]) if mode == "unstable-canvas" else 680, int(suffix[:3], 16))
        html += 'style="width: 99.1254%%; height: %d.5%%; top: 0%%; left: 0%%;"></canvas>' % int(suffix[:2], 16)
        page = [' style="width: 5px;"', ' data-loaded="true"'][::1 if turn["round"] == "1" else -1]
        if mode == "unstable-page" and turn["round"] == "2":
            page.pop(0)
        html += '<div class="page" data-page-number="2" role="region" data-l10n-id="pdfjs-page-landmark" '
        html += 'data-l10n-args="{}"%s></div>' % "".join(page)
    if turn["capture"] == "reading-view" or bad and mode == "unstable-height":
        html += '<div class="markdown-preview-sizer markdown-preview-section" style="padding-bottom: 5px; '
        html += 'min-height: %dpx;">' % int(turn["round"] if mode == "unstable-height" else suffix[:3], 16)
    if bad and mode == "unstable":
        html += " drawn in round " + turn["round"]
    if bad and mode == "unstable-id":
        html += " app://%s/vault/pic.png" % uuid.uuid4().hex
    if bad and mode == "unstable-suffix":
        html += '<p id="x-%s">' % uuid.uuid4().hex[:16]
    if bad and mode in ("empty", "lost"):
        html, outcome["empty"] = "", mode == "empty"
    outcome["mermaid"], outcome["opened_pdfs"] = [], ["Sub/x.pdf"] if doc == "a.md" else []
    if bad and mode.startswith("diagram"):
        html += '<div class="mermaid">1</div><p><code>class="mermaid"</code><div class="x mermaid node-insert-event">2</div>'
        html += '<p class="mermaid-x not-mermaid">'
        html += '<div class="mermaid">written</div>'
        outcome["mermaid"] = ["A-->B\n", "é " + turn["round"] if mode == "diagram-unstable" else "é", None]
        if mode == "diagram-lost":
            outcome["mermaid"].pop()
    page = out / turn["output"]
    page.parent.mkdir(parents=True, exist_ok=True)
    if not (mode == "missing" and bad):
        page.write_text(html)
    return outcome


runtime = {
    "obsidian": {"app": os.environ.get("FAKE_APP", version), "installer": version, "electron": "1", "chrome": "1"},
    "environment": {"viewport": job["viewport"], "render_width": job["render_width"],
                    "theme": "dark" if mode == "environment" and first_worker else "light"},
}
for number, turn in enumerate(job["turns"]):
    while number == int(os.environ.get("FAKE_WAIT_AT", -1)) and not (mounts["/job"] / "pause").exists():
        if not mounts["/job"].exists():
            sys.exit(1)  # the run is over
        time.sleep(0.02)
    if (mounts["/job"] / "pause").exists():
        break
    if number == int(os.environ.get("FAKE_CRASH_AT", -1)):
        sys.exit(3)
    time.sleep(float(os.environ.get("FAKE_SECONDS", 0)))
    outcome = turn_report(turn)
    if mode == "unreported" and number == len(job["turns"]) - 1:
        break
    partial = out / "outcomes" / f"{number}.tmp"
    partial.write_text(json.dumps({"outcome": outcome, "runtime": runtime}))
    partial.rename(partial.with_suffix(".json"))
