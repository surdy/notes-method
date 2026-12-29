#!/usr/bin/env python3
"""Look for notes that notesmith-ofm reads differently from Obsidian, and make cases of them.

    tools/obsidian-fuzz/fuzz.py run --work WORK [--seed SEED] [--count COUNT] [--add]
    tools/obsidian-fuzz/fuzz.py note SEED NUMBER...
    tools/obsidian-fuzz/fuzz.py check

`run` makes the notes, asks both, shrinks what differs, confirms it with the capture tool, and
leaves WORK/report.md and WORK/notes. With --add the notes also go into the corpus. The same
command goes on after a stop. See README.md next to this file.
"""

import argparse
import collections
import hashlib
import json
import os
import pathlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import generate  # noqa: E402
import look  # noqa: E402
import shrink  # noqa: E402

capture = look.capture
ROOT, FIXTURES = look.ROOT, look.FIXTURES
CORPUS = ROOT / look.VAULT
CARGO = "cargo run --quiet --release --locked -p notesmith-parity --"
BATCH = 6000  # notes, of which what is found is kept in WORK
TO_SHRINK = 300  # notes
EXAMPLES = 3  # notes of each group to shrink
OPTIONS = ("html", "embeds", "usual_html", "usual")
PDF = re.compile(r"[\w./]*\.pdf(?:#page=\d+)?")

# Rough signs of the features of a note, only to see whether a new text of a known group is
# about something else than the known cases.
FEATURES = {name: re.compile(pattern, re.MULTILINE) for name, pattern in {
    "properties": r"\A\ufeff?---", "headings": r"^\W*#{1,6}\s|^ {0,3}(?:=+|-+)\s*$", "quotes": r"^\s*>", "callouts": r"\[!",
    "lists": r"^\W*(?:[-+*]|\d+[.)])\s", "tasks": r"[-+*.)]\s+\[.\]", "tables": r"\|.*[\r\n]+.*-", "code blocks": r"`{3}|~{3}|^(?: {4}|\t)",
    "code": r"(?<!`)`(?!``)", "math": r"\$", "comments": r"%%", "footnotes": r"\[\^", "inline footnotes": r"\^\[", "highlights": r"==",
    "strikethrough": r"~~", "emphasis": r"[*_]", "embeds": r"!\[\[", "wikilinks": r"(?<!!)\[\[", "links": r"\]\(|\]:|\]\[", "addresses": r"(?i)https?:|www\.|\S@\S",
    "tags": r"(?<!\S)#\S", "block ids": r"\^[\w-]+\s*$", "raw HTML": generate.HTML.pattern, "escapes": r"\\", "entities": r"&\S+;",
    "odd spaces": r"[\u00a0\u2000-\u200f\u3000\ufeff]", "carriage returns": r"\r(?!\n)", "tabs": r"\t"}.items()}


class FuzzError(Exception):
    pass


def features(text):
    return {name for name, pattern in FEATURES.items() if pattern.search(text)}


def key(failure):
    """The group of `notesmith-parity report` that a failure is in. A parser that gives no answer
    does so for one reason in one place, which only the message tells."""
    group = failure["group"]
    if failure["feature"] == "no answer":
        group += ": " + re.sub(r"\d+", "0", failure["candidate"].split("\n")[0])[:150]
    area = failure["kind"].partition("/")[0]
    return area, failure["feature"], group.removesuffix(": ")


def folder_of(group):
    """The feature that a new case is filed under: what the judge calls the place of the first difference."""
    return re.sub(r"[^a-z0-9]+", "-", re.sub(r"(?<=[a-z])(?=[A-Z])", "-", group[1]).lower()).strip("-") or "other"


def note_name(text):
    """As `commonmark` and `gfm` do it: the start of the SHA-256 of the note."""
    return hashlib.sha256(text.encode()).hexdigest()[:10]


# A text with a difference: the first failure in it that is in the group, and how many notes have this text.
Example = collections.namedtuple("Example", "text kind failure notes")


def by_group(notes, own=()):
    """`notes` are (text, failures). The groups, each with an `Example` for every text in it, the shortest
    first. A text in `own` was given by hand, so it has groups for itself: `key` and its number."""
    groups = collections.defaultdict(dict)
    for text, failures in notes:
        alone = (own.index(text),) if text in own else ()
        first = {}
        for failure in failures:
            first.setdefault(key(failure) + alone, failure)
        for group, failure in first.items():
            before = groups[group].get(text)
            groups[group][text] = before._replace(notes=before.notes + 1) if before else Example(text, failure["kind"], failure, 1)
    return {group: sorted(found.values(), key=lambda entry: shrink.size(entry.text)) for group, found in groups.items()}


def notes_in(found):
    return sum(example.notes for example in found)


# --- The round ----------------------------------------------------------------------------------

class Round:
    """What was done stays in `work`, step by step, so that a run which was stopped can go on."""

    def __init__(self, work, generator, count, own=(), say=lambda text: print(text, file=sys.stderr, flush=True)):
        self.work, self.generator, self.count, self.say = work, generator, count, say
        self.own = list(own)  # texts that somebody wrote, to ask about as well
        self.errors = look.Errors()  # of the step that is being done
        self.seconds = json.loads(self.path("seconds").read_text()) if self.path("seconds").exists() else {}

    def path(self, name):
        return self.work / f"{name}.json"

    def step(self, name, make):
        """What `make` returned, now or in an earlier run. Its file also has the errors of that time, so
        that there is never one without the other."""
        path = self.path(name)
        if not path.exists():
            started = time.monotonic()
            self.errors.take()
            self.errors.add(*self.unfinished().get(name, (0, [])))
            path.parent.mkdir(parents=True, exist_ok=True)
            try:
                made = make()
                self.seconds[name] = round(time.monotonic() - started)
                write(path, {"made": made, "errors": [self.errors.count, self.errors.examples]})
            except BaseException:
                if not path.exists():
                    self.keep_errors({name: self.errors.take()})
                raise
            write(self.path("seconds"), self.seconds)
        return json.loads(path.read_text())["made"]

    def unfinished(self):
        """The errors of steps that were stopped, failed or have to be done again. They count together with those of the
        next attempt, which may not have them again. Once a step is done, its own file has all of them."""
        path = self.path("unfinished")
        return json.loads(path.read_text()) if path.exists() else {}

    def keep_errors(self, errors):
        write(self.path("unfinished"), {**self.unfinished(), **errors})

    def steps(self):
        """The files of all steps that are done, by name."""
        files = [*self.work.glob("checked.json"), *sorted(self.work.glob("batches/*.json")), *self.work.glob("shrunk.json"), *sorted(self.work.glob("confirmed-*.json"))]
        return {path.relative_to(self.work).as_posix().removesuffix(".json"): path for path in files}

    def all_errors(self):
        """How many errors Obsidian reported that belong to no note, and some of them, for every step."""
        return {**self.unfinished(), **{name: json.loads(path.read_text())["errors"] for name, path in self.steps().items()}}

    def begin(self, about):
        """Only the same round may go on in the same folder."""
        self.work.mkdir(parents=True, exist_ok=True)
        about = json.loads(json.dumps({**about, "own": [note_name(text) for text in self.own]}))
        path = self.path("round")
        if not path.exists():
            if any(self.work.iterdir()):
                raise FuzzError(f"{self.work} has something else in it")
            write(path, about)
        before = json.loads(path.read_text())
        if changed := [name for name in about if about[name] != before.get(name)]:
            raise FuzzError(f"cannot go on in {self.work}, not the same as then: {', '.join(changed)}")

    def judged_by(self, fingerprint):
        """Another judge or parser is asked again about everything. What Obsidian captured for it stays."""
        path = self.path("judge")
        if path.exists() and json.loads(path.read_text()) == fingerprint:
            return
        # The hash comes last, so that a stop in between does not leave answers of the old one.
        if old := {name: answers for name, answers in self.steps().items() if name != "checked"}:
            self.say("notesmith-parity is not the same as before, so it is asked again")
            errors = self.all_errors()
            self.keep_errors({name: errors[name] for name in old})
            for answers in old.values():
                answers.unlink()
        write(path, fingerprint)

    def ask(self, looking):
        """Returns the notes in which something differs, those without an answer, those with an approved
        difference, also if there are others in them, and what was left out."""
        differing, silent, approved, left_out = [], [], [], generate.LeftOut()
        numbers = range(0, self.count, BATCH)
        for number, start in enumerate(numbers):
            def batch():
                self.generator.left_out = generate.LeftOut()
                texts = {f"n{at:07}": self.generator.note(at) for at in range(start, min(start + BATCH, self.count))}
                if not number:
                    texts |= {f"own{at:04}": text for at, text in enumerate(self.own)}
                found = looking(texts)
                for name, answer in found.items():
                    if "embeds" in answer:
                        differs = "differs there" if answer["embeds"] else "is the same"
                        self.generator.left_out.add(f"option: embeds, on the page only, which {differs}", [texts[name]])
                return {"left_out": self.generator.left_out.found,
                        "notes": {name: [texts[name], answer] for name, answer in sorted(found.items())
                                  if answer.get("failures") or answer.keys() & {"no_answer", "approved"}}}

            made = self.step(f"batches/{number:04}", batch)
            self.say(f"batch {number + 1} of {len(numbers)}: {len(made['notes'])} notes to look into")
            for reason, (count, texts) in made["left_out"].items():
                left_out.add(reason, texts, count)
            for name, (text, answer) in made["notes"].items():
                if "no_answer" in answer:
                    silent.append([name, text, answer["no_answer"]])
                if "approved" in answer:
                    approved.append([name, text, answer["approved"]])
                if answer.get("failures"):
                    differing.append([name, text, answer["failures"]])
        return differing, silent, approved, left_out.found

    def shrink(self, groups, looking):
        """The shortest notes of each group, made shorter. As many groups as possible first."""
        jobs = [(text, kind, group) for turn in range(EXAMPLES) for group, found in groups.items() for text, kind, _, _ in found[turn:turn + 1]]
        jobs = jobs[:max(TO_SHRINK, len(groups))]

        def ask(texts, kinds):
            return {name: {(failure["kind"], key(failure)) for failure in answer.get("failures", ())}
                    for name, answer in looking(texts, kinds).items()}

        def allowed(text):
            return not generate.left_out(text, self.generator.options)

        def make():
            """Asks once more in the end, for what exactly differs in the short notes."""
            # A thousand viewers of PDFs take many minutes, and hardly any difference is about them.
            others = {f"p{at}": (at, PDF.sub("lamp.png", text)) for at, (text, _, _) in enumerate(jobs) if PDF.search(text)}
            same = ask({name: text for name, (_, text) in others.items()}, {name: [jobs[at][1]] for name, (at, _) in others.items()}) if others else {}
            texts = [text for text, _, _ in jobs]
            for name, (at, text) in others.items():
                if (jobs[at][1], jobs[at][2][:3]) in same.get(name, ()) and allowed(text):
                    texts[at] = text
            done = shrink.shrink([(text, kind, group[:3]) for text, (_, kind, group) in zip(texts, jobs)], ask, allowed, say=self.say)
            names = {f"s{number}": text for number, text in enumerate(sorted({text for text, _ in done}))}
            found = {names[name]: answer.get("failures", []) for name, answer in (looking(names) if names else {}).items()}
            return [[text, finished, next((failure for failure in found[text] if key(failure) == group[:3]), None)]
                    for (text, finished), (_, _, group) in zip(done, jobs)]

        shrunk = collections.defaultdict(list)
        for (_, _, group), (text, finished, failure) in zip(jobs, self.step("shrunk", make), strict=True):
            if text not in [entry["text"] for entry in shrunk[group]]:
                shrunk[group].append({"text": text, "finished": finished, "failure": failure})
        return {group: sorted(found, key=lambda entry: shrink.size(entry["text"])) for group, found in shrunk.items()}

    def confirm(self, shrunk, capturing):
        """Captures the shortest note of every group as the corpus is captured, and if that does not have the
        difference, the next one. Returns for each group its case, or why there is none."""
        found, open_groups = {}, dict(shrunk)
        for turn in range(EXAMPLES):
            texts = {group: entries[turn]["text"] for group, entries in open_groups.items() if turn < len(entries)}
            if not texts:
                break
            names = {}  # one note can be the shortest of several groups
            for group, text in sorted(texts.items()):
                names.setdefault(text, f"{folder_of(group)}/{note_name(text)}.md")
            # Also those from before, when the same round went on with --known.
            answers = {name: answer for path in sorted(self.work.glob("confirmed-*.json")) for name, answer in json.loads(path.read_text())["made"].items()}
            if missing := {name: text for text, name in names.items() if name not in answers}:
                number = note_name("\n".join(sorted(missing)))
                answers |= self.step(f"confirmed-{number}", lambda: capturing(missing, number))
            for group, text in texts.items():
                answer, entry = answers[names[text]], open_groups[group][turn]
                if "no_answer" in answer:
                    found[group] = {**entry, "outcome": "no stable answer", "why": answer["no_answer"]}
                elif not answer["failures"]:
                    found[group] = {**entry, "outcome": "only in the quick way"}
                else:
                    same = [failure for failure in answer["failures"] if key(failure) == group[:3]]
                    found[group] = {**entry, "outcome": "confirmed" if same else "confirmed in another group", "note": names[text],
                                    "failure": (same or answer["failures"])[0]}
                    del open_groups[group]
        return found


def elsewhere(shrunk):
    """Groups that only have the same difference in another place, such as `~~[^A]~~` when there is
    `[^A]`, each with the group that has the shorter text. A fix of that one should fix both. If
    it does not, the next round finds it again."""
    found, first = {}, []
    for group, entries in sorted(shrunk.items(), key=lambda item: (shrink.size(item[1][0]["text"]), item[0])):
        end, text = (group[0], group[1], group[2].rpartition(" > ")[2]), entries[0]["text"]
        same = [other for other, its_end, its_text in first if its_end == end and its_text in text and (its_text != text or other[:3] != group[:3])]
        if same:
            found[group] = same[0]
        else:
            first.append((group, end, text))
    return found


def write(path, value):
    write_whole(path, (json.dumps(value, indent=1, ensure_ascii=True) + "\n").encode())


def write_whole(path, content):
    """After a stop there is all of it or nothing."""
    partial = path.with_name(f".{path.name}.partial")
    partial.write_bytes(content)
    partial.rename(path)


def capture_notes(work, judge, jobs, notes, number):
    """What differs in these notes according to capture.py, which gives each a launch of its own, twice."""
    root = work / f"confirm-{number}"
    vault, out = root / look.VAULT, root / FIXTURES / "captures/fuzz"
    if not vault.exists():
        partial = root / "vault.partial"
        shutil.rmtree(partial, ignore_errors=True)
        shutil.copytree(look.SHARED, partial / "shared")
        for name, text in notes.items():
            (partial / name).parent.mkdir(exist_ok=True)
            (partial / name).write_bytes(text.encode())
        vault.parent.mkdir(parents=True, exist_ok=True)
        partial.rename(vault)
    write_whole(root / FIXTURES / "vaults.txt", f"{look.VAULT}\n".encode())
    kept = root / "work"
    if not (out / "capture.json").exists():
        out.parent.mkdir(parents=True, exist_ok=True)
        command = [ROOT / "tools/obsidian-capture/capture.py", "--reading-view", "0", "--vault", vault, "--out", out, "--work", kept,
                   "--jobs", str(jobs), *(["--resume"] if (kept / "fingerprint.json").exists() else [])]
        # Also what is in `shared`, because a candidate finds embedded notes among the documents.
        subprocess.run(command, stdout=sys.stderr)
        if not (out / "capture.json").exists():
            raise FuzzError("capture.py did not finish. The same command goes on from there")
    rejected = {entry["path"]: entry["reason"] for entry in json.loads((out / "capture.json").read_text())["rejected"]}
    asked = [name for name in notes if name not in rejected]
    # The parser would not find what these embed.
    if helpers := [path for path in rejected if path not in notes]:
        raise FuzzError(f"capture.py rejected {helpers}")
    judged = judge.failures(root, [f"fuzz/{name}" for name in asked])
    return {**{name: {"no_answer": rejected[name]} for name in notes if name in rejected}, **{name: {"failures": look.to_fix(judged[f"fuzz/{name}"])} for name in asked}}


def known_groups(judge):
    """The groups that already have a case in the corpus, with the notes in them."""
    notes, texts = [], {}
    for line in (ROOT / FIXTURES / "vaults.txt").read_text().splitlines():
        folder = ROOT / line
        made = capture.read_made_notes(folder)[0]
        shared = folder / "shared" if folder.parent == CORPUS.parent else None
        for path in capture.discover_documents(folder):
            helper = shared and (path.startswith("shared/") or path.split("/")[0] == pathlib.PurePosixPath(path).stem)
            if not helper:
                texts[f"{folder.name}/{path}"] = made[path] if path in made else (folder / path).read_bytes().decode(errors="replace")
    failures = judge.failures(ROOT, list(texts))
    for name, found in failures.items():
        notes.append((name, look.to_fix(found)))
    return {group: sorted({(example.text, texts[example.text]) for example in found}) for group, found in by_group(notes).items()}


def other_features(text, known):
    """What this note has that none of the known cases of its group has. If there is something, the
    group may have two causes."""
    return sorted(features(text) - set().union(*(features(other) for _, other in known)))


# --- The report ---------------------------------------------------------------------------------

def shown(text):
    """On one line, without anything that nobody can see."""
    shown = json.dumps(text, ensure_ascii=False)
    shown = "".join(char if char.isprintable() else f"\\u{{{ord(char):x}}}" for char in shown)
    fence = "`" * (max(map(len, re.findall(r"`+", shown)), default=0) + 1)
    return f"{fence}{' ' * ('`' in shown)}{shown}{' ' * ('`' in shown)}{fence}"


def report(about, asked, groups, known, results, texts_of_own, seconds, errors):
    """`results` has for each group what became of its shortest note, and `errors` those that belong to no note, by step."""
    differing, silent, approved, left_out = asked
    # Those given by hand were chosen because they differ, so they are not in the rate.
    by_hand = {entry[0] for entry in (*differing, *silent, *approved) if entry[0].startswith("own")}
    unanswered = sum(name not in by_hand for name, _, _ in silent)
    wrong, answered = sum(name not in by_hand for name, _, _ in differing), about["count"] - unanswered
    found = [group for group in groups if len(group) == 3]
    lines = [f"# Round with seed {about['seed']}", "",
             f"- {about['count']} notes, {unanswered} of them without an answer from Obsidian",
             f"- **{wrong} notes differ, {100 * wrong / max(1, answered):.2f} %**, in {len(found)} groups, "
             f"{sum(group in known for group in found)} of them known",
             *([f"- and {about['own']} notes given by hand, see below"] if about["own"] else []),
             f"- generator {about['generator']}, options: {', '.join(about['options']) or 'none'}",
             f"- commit {about['commit']}",
             f"- the quick way gave the same as the committed captures for {about['checked']['pages']} pages and the metadata of "
             f"{about['checked']['metadata']} notes",
             f"- {sum(seconds.values()) / 60:.0f} minutes", ""]
    if unassigned := sum(count for count, _ in errors.values()):
        lines[2:2] = [f"**Not clean: Obsidian reported {unassigned} errors that belong to no note.** See the end.", ""]

    def section(title, rows, none=None):
        if rows or none:
            lines.extend([f"## {title}", "", *(rows or [none]), ""])

    def name(group):
        area, feature, what = group[:3]
        return f"{'page' if area == 'html' else area}, {feature}: {what}".replace("\n", " ")

    def order(group):
        return -notes_in(groups[group]), group

    def detail(group):
        result = results.get(group)
        if not result:
            return [f"  - not shrunk: {shown(groups[group][0].text)}"]
        rows = [f"  - {shown(result['text'])}" + ("" if result["finished"] else " (not yet as short as it could be)")]
        failure = result["failure"]
        if failure and (failure["obsidian"] or failure["candidate"]):
            rows += [f"  - Obsidian {shown(failure['obsidian'])}", f"  - {look.CANDIDATE} {shown(failure['candidate'])}"]
        return rows + [f"  - also {shown(text)}" for text in result.get("also", ())]

    made = [group for group in sorted(groups, key=order) if results.get(group, {}).get("note")]
    rows = []
    for group in made:
        result = results[group]
        other = "" if result["outcome"] == "confirmed" else f". The capture has it in another group: {name(key(result['failure']))}"
        rows += [f"- {notes_in(groups[group])} × {name(group)}{' (known)' if group in known else ''}{' (by hand)' if group[3:] else ''}{other}", f"  - `{result['note']}`", *detail(group)]
    section("New cases", rows, "None.")
    rows = []
    for group in sorted((group for group, result in results.items() if result["outcome"] == "elsewhere"), key=order):
        rows.append(f"- {notes_in(groups[group])} × {name(group)}: {shown(results[group]['text'])}, as {shown(results[group]['like'])}")
    section("Probably the same as a shorter one, so without a note", rows)
    rows = []
    for group in sorted((group for group in groups if group in known and results.get(group, {}).get("outcome") in (None, "known")), key=order):
        rows += [f"- {notes_in(groups[group])} × {name(group)}", *detail(group),
                 f"  - {len(known[group])} known cases, such as `{known[group][0][0]}`"]
        text = results.get(group, {}).get("text") or groups[group][0].text
        if other := other_features(text, known[group]):
            rows.append(f"  - **look at this**: no known case has {', '.join(other)}, so it may have another cause")
    section("Known groups", rows)
    for outcome, title in (("only in the quick way", "Only in the quick way, so a fault of the method"),
                           ("no stable answer", "The capture tool rejects the note")):
        rows = []
        for group in sorted(group for group, result in results.items() if result["outcome"] == outcome):
            why = results[group].get("why")
            rows += [f"- {notes_in(groups[group])} × {name(group)}", *detail(group), *([f"  - {shown(why)}"] if why else [])]
        section(title, rows)
    rows = [f"- {notes_in(groups[group])} × {name(group)}\n  - {shown(groups[group][0].text)}" for group in sorted(groups, key=order)
            if group not in known and group not in results]
    section("Too many groups to look into. Run it again when the others are fixed", rows)
    if texts_of_own:
        found = {text: failures for _, text, failures in differing}
        none = {text: why for _, text, why in silent}
        approved_ones = {text for _, text, _ in approved}
        section("Notes given by hand", [f"- {shown(text)}: " + (
            f"no answer, {shown(none[text])}" if text in none else
            "; ".join(sorted({name(key(failure)) for failure in found[text]})) if text in found else
            "only what is approved" if text in approved_ones else "the same") for text in texts_of_own])
    section("No answer from Obsidian", [f"- {shown(text)}: {shown(why)}" for _, text, why in silent])
    rows = []
    others = {name for name, _, _ in differing}
    for why in sorted({why for _, _, reasons in approved for why in reasons}):
        its = [(name, text) for name, text, reasons in approved if why in reasons and name not in by_hand]
        rows += [f"- {len(its)} × {why}; {sum(name in others for name, _ in its)} of these notes differ in something else, too",
                 *(f"  - {shown(text)}" for text in sorted({text for _, text in its}, key=shrink.size)[:generate.LeftOut.KEPT])]
    section("Approved differences, which do not count. With examples, to see whether that is right", rows)
    rows = []
    for why, (count, texts) in sorted(left_out.items()):
        rows += [f"- {count} × {why}", *(f"  - {shown(text)}" for text in texts)]
    section("Left out of the notes, and drawn again. With examples, to see whether that is right", rows)
    rows = []
    for step, (count, examples) in sorted(errors.items()):
        rows += [f"- {count} × in `{step}`, of these different ones:", *(f"  - {shown(text)}" for text in examples)] if count else []
        if len(examples) == look.Errors.KEPT:
            rows.append("  - and maybe others, which were not kept")
    section("Errors that belong to no note", rows)
    return "\n".join(lines)


# --- The commands -------------------------------------------------------------------------------

def commit():
    done = subprocess.run(["git", "-C", ROOT, "describe", "--always", "--dirty", "--abbrev=10", "--exclude=*"], capture_output=True, text=True)
    return done.stdout.strip() or "unknown"


def own_notes(folder):
    return [path.read_bytes().decode() for path in sorted(folder.rglob("*.md"))] if folder else []


def options_of(args):
    chosen = {name: True for name in OPTIONS if getattr(args, name)}
    if "usual" in chosen and "usual_html" in chosen:
        sys.exit("--usual and --usual-html are two kinds of notes: one round for each")
    return chosen | {"html": True} if "usual_html" in chosen else chosen


def run(args, stop):
    options = options_of(args)
    generator = generate.Generator(args.seed, options)
    this = Round(args.work.resolve(), generator, args.count, own_notes(args.notes))
    this.begin({"seed": args.seed, "count": args.count, "options": list(options), "generator": generator.sha256,
                "commit": commit(), "tool": look.capture.tool_hashes(), "this tool": own_hashes()})
    command = shlex.split(args.judge)
    judged_by = fingerprint(command)
    this.judged_by(judged_by)
    judge = look.Judge(command, stop)
    obsidian = look.Obsidian(stop)
    try:
        def check():
            return checked(obsidian, this.work, this.errors)

        compared = this.step("checked", check)
        looking = look.Look(obsidian, judge, stop, args.jobs, options.get("embeds", False), this.work, this.errors)
        asked = this.ask(looking)
        groups = by_group(((text, failures) for _, text, failures in asked[0]), this.own)
        # The notes of the corpus can be larger, and it is not about their time here.
        known = known_groups(look.Judge(command, stop, seconds=20))
        shrunk = this.shrink(groups, looking)
        to_confirm = {group: found for group, found in shrunk.items() if args.known or group not in known}
        repeated = elsewhere(to_confirm)
        to_confirm = {group: found for group, found in to_confirm.items() if group not in repeated}
        results = {group: {**found[0], "outcome": "known"} for group, found in shrunk.items() if group in known}
        results |= {group: {**shrunk[group][0], "outcome": "elsewhere", "like": shrunk[like][0]["text"]} for group, like in repeated.items()}
        results |= this.confirm(to_confirm, lambda notes, number: capture_notes(this.work, judge, args.jobs, notes, number))
        if fingerprint(command) != judged_by:
            raise FuzzError("notesmith-parity has changed meanwhile. The same command asks the new one")
    finally:
        obsidian.close()
    for group, result in results.items():
        result["also"] = [entry["text"] for entry in shrunk[group] if entry["text"] != result["text"]]
    about = json.loads(this.path("round").read_text())
    errors = this.all_errors()
    text = report({**about, "own": len(this.own), "checked": compared}, asked, groups, known, results, this.own, this.seconds, errors)
    (this.work / "report.md").write_text(text)
    made = {result["note"]: result["text"] for result in results.values() if result.get("note")}
    remove_old_notes(this.work / "notes", made)
    save_notes(this.work / "notes", made)
    print(f"{len(asked[0])} notes differ, in {len(groups)} groups. {len(made)} new cases are in {this.work / 'notes'}, "
          f"and the report is {this.work / 'report.md'}")
    if unassigned := sum(count for count, _ in errors.values()):
        this.say(f"not clean: Obsidian reported {unassigned} errors that belong to no note. They are at the end of the report")
    if args.add:
        new = save_notes(CORPUS, made)
        print(f"{new} notes added to {CORPUS}. Next: see 'Adding cases' in {CORPUS.parent / 'README.md'}")


def remove_old_notes(folder, notes):
    """Those that this tool wrote there when the round had other results, for example before a fix."""
    for path in folder.glob("*/*.md"):
        if path.relative_to(folder).as_posix() not in notes and path.stem == hashlib.sha256(path.read_bytes()).hexdigest()[:10]:
            path.unlink()


def save_notes(folder, notes):
    """Returns how many were not there yet."""
    new = 0
    for name, text in notes.items():
        path = folder / name
        # The same text can come out for another feature.
        there = list(folder.glob(f"*/{path.name}"))
        if other := [path for path in there if path.read_bytes() != text.encode()]:
            raise FuzzError(f"{other[0]} is not the note that its name stands for. Delete it, and run this again")
        if not there:
            path.parent.mkdir(parents=True, exist_ok=True)
            write_whole(path, text.encode())
            new += 1
    return new


def checked(obsidian, folder=None, errors=None):
    compared, different = look.check(obsidian, folder, errors=errors)
    if different:
        raise FuzzError(f"the quick way is not to be trusted. It differs from the committed captures in {len(different)} of "
                        f"{sum(compared.values())}:\n" + "\n".join(different[:20]))
    return compared


def own_hashes():
    """Of what decides here which notes come out and what they are asked, apart from the generator."""
    files = [*sorted(look.HERE.glob("*.js")), *sorted(look.HERE.glob("[!t]*.py")), *sorted(path for path in look.SHARED.rglob("*") if path.is_file())]
    return {path.relative_to(ROOT).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest() for path in files}


def fingerprint(command):
    """Tells whether the judge and the parser in it are the same. Cargo also builds them for this, which must
    not count as time of the parser."""
    done = subprocess.run([*command, "fingerprint"], cwd=ROOT, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL, text=True)
    if done.returncode or not re.fullmatch(r"[0-9a-f]{64}\n", done.stdout):
        raise FuzzError(f"{shlex.join(command)} does not run")
    return done.stdout.strip()


def main(argv=None):
    parser = argparse.ArgumentParser(description="Look for notes that notesmith-ofm reads differently from Obsidian.")
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("run", help="a round")
    one.add_argument("--work", type=pathlib.Path, required=True, help="folder that keeps what is done, and gets the report and the notes")
    one.add_argument("--seed", type=int, default=1, help="another one gives other notes (default: %(default)s)")
    one.add_argument("--count", type=int, default=10000, help="how many notes to make (default: %(default)s)")
    one.add_argument("--notes", type=pathlib.Path, metavar="FOLDER", help="ask about these notes, too")
    one.add_argument("--known", action="store_true", help="also make cases for known groups")
    one.add_argument("--add", action="store_true", help="put the new cases into the corpus")
    one.add_argument("--jobs", type=int, default=min(3, capture.default_jobs()), help="how many Obsidians to run at a time (default: %(default)s)")
    one.add_argument("--judge", default=CARGO, metavar="COMMAND", help="how to run notesmith-parity (default: %(default)s)")
    note = commands.add_parser("note", help="print notes of a round as JSON")
    note.add_argument("seed", type=int)
    note.add_argument("numbers", type=int, nargs="+")
    for command in (one, note):
        command.add_argument("--html", action="store_true", help="notes with raw HTML")
        command.add_argument("--embeds", action="store_true", help="notes with embeds")
        command.add_argument("--usual-html", action="store_true", help="only notes with HTML as people write it, most of it right")
        command.add_argument("--usual", action="store_true", help="only ordinary notes, nearly all of it right")
    commands.add_parser("check", help="compare the quick way with the committed captures, which every round begins with")
    args = parser.parse_args(argv)
    if args.command == "note":
        generator = generate.Generator(args.seed, options_of(args))
        for number in args.numbers:
            print(json.dumps(generator.note(number), ensure_ascii=False))
        return 0
    if args.command == "run" and (args.count < 1 or args.jobs < 1):
        parser.error("--count and --jobs must be at least 1")
    stop = threading.Event()
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda *_: os.kill(os.getpid(), signal.SIGINT))
    try:
        if args.command == "run":
            run(args, stop)
        else:
            obsidian = look.Obsidian(stop)
            try:
                compared = checked(obsidian)
            finally:
                obsidian.close()
            print(f"the same for {compared['pages']} pages and the metadata of {compared['metadata']} notes")
    except (KeyboardInterrupt, look.Stopped):
        stop.set()
        print("stopped. The same command goes on from there", file=sys.stderr)
        return 130
    except (FuzzError, look.LookError, capture.CaptureError, OSError) as error:
        print(f"fuzzing failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
