"""Makes a note as short as it can be with the same difference.

Asking for one text takes as long as asking for a thousand, so every step tries many deletions at
once: of halves, quarters and so on down to single characters. The shortest text that still has
the difference is the next one, and the one after that may be all deletions that worked, at once.
"""

import re

STEPS = 40
CANDIDATES = 18000  # for each step, for all notes together
FEWEST, MOST = 40, 2000  # for each note
WORD = re.compile(r"[^\W_]{2,}")


def size(text):
    """What to make smaller. Letters that need several bytes are worse than others, and so is a CR."""
    return len(text.encode()), text.count("\r"), text


def simpler(text):
    """The edits to try, as (start, end, new text), the largest first."""
    length = max(1, len(text) // 2)
    while True:
        for start in range(0, len(text), length):
            yield start, min(len(text), start + length), ""
        if length == 1:
            break
        length = (length + 1) // 2 if length > 2 else 1
    for match in WORD.finditer(text):
        yield *match.span(), "a"
    for at, char in enumerate(text):
        if ord(char) > 127:
            yield at, at + 1, "a"
        elif char == "\r":
            yield at, at + (2 if text[at + 1:at + 2] == "\n" else 1), "\n"


def edited(text, edits):
    for start, end, new in sorted(edits, reverse=True):
        text = text[:start] + new + text[end:]
    return text


def apart(edits):
    """As many of the edits as do not touch each other, the first ones first."""
    chosen = []
    for edit in edits:
        if all(edit[1] <= other[0] or edit[0] >= other[1] for other in chosen):
            chosen.append(edit)
    return chosen


class Shrinking:
    """One note on its way. Call `candidates`, find out which of them have the difference, and tell `take`."""

    def __init__(self, text, allowed=lambda text: True):
        self.text, self.allowed = text, allowed
        self.together, self.at, self.tried, self.done = [], 0, {}, False

    def candidates(self, most):
        edits = list(simpler(self.text))
        self.tried, at = dict.fromkeys(self.together), self.at
        while at < len(edits) and len(self.tried) < most:
            candidate = edited(self.text, [edits[at]])
            if size(candidate) < size(self.text) and candidate.strip() and self.allowed(candidate):
                self.tried.setdefault(candidate, edits[at])
            at += 1
        self.at = at if at < len(edits) else None
        return list(self.tried)

    def take(self, failing):
        """`failing` are those of the candidates that have the difference."""
        good = sorted((text for text in self.tried if text in failing), key=size)
        if not good:
            self.together = []
            # Not all could be tried at once, so there may be more. Otherwise this is the end.
            self.done, self.at = self.at is None, self.at or 0
            return
        edits = apart(sorted((self.tried[text] for text in good if self.tried[text]), key=lambda edit: edit[0] - edit[1]))
        halves = [edits, edits[::2], edits[1::2], edits[:len(edits) // 2], edits[len(edits) // 2:]] if len(edits) > 1 else []
        together = dict.fromkeys(edited(self.text, some) for some in halves)
        self.text = good[0]
        self.together = [text for text in together if text.strip() and self.allowed(text) and size(text) < size(self.text)]
        self.at = 0


def shrink(jobs, look, allowed=lambda text: True, steps=STEPS, say=lambda text: None):
    """`jobs` are (text, kind, key): the note and the difference that has to stay. `look(texts by name, kinds)`
    gives what differs as {name: {(kind, key), …}}. Returns (text, whether that is really the end) for each."""
    running = [Shrinking(text, allowed) for text, _, _ in jobs]
    known = {}  # what differs in a text, for the kinds it was asked for
    for step in range(steps):
        active = [number for number, one in enumerate(running) if not one.done]
        if not active:
            break
        most = min(MOST, max(FEWEST, CANDIDATES // len(active)))
        wanted = {number: running[number].candidates(most) for number in active}
        ask = {}
        for number, texts in wanted.items():
            for text in texts:
                if (text, jobs[number][1]) not in known:
                    ask.setdefault(text, set()).add(jobs[number][1])
        names = {f"s{at}": text for at, text in enumerate(ask)}
        found = look(names, {name: sorted(ask[text]) for name, text in names.items()}) if names else {}
        for name, text in names.items():
            for kind in ask[text]:
                known[text, kind] = {key for at, key in found.get(name, ()) if at == kind}
        for number, texts in wanted.items():
            _, kind, key = jobs[number]
            running[number].take({text for text in texts if key in known[text, kind]})
        say(f"shrinking, step {step + 1}: {len(names)} notes, {len(active)} not finished before it")
    return [(one.text, one.done) for one in running]
