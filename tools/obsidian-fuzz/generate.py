"""Makes notes that Obsidian and a parser may read differently.

One half is from a grammar, which puts every feature into every other one. The other half are
changed notes of the corpus. What a note is depends on the seed, its number, the options, this
file and the notes of the corpus that it starts from, and on nothing else; `sha256` covers the
last three.
"""

import hashlib
import json
import pathlib
import random
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]
CORPUS = ROOT / "test-fixtures/obsidian-parity/corpus"
# Written for this project. A change of an example in a specification would be under its licence.
SOURCES = ("handwritten", "interactions", "links")
LONGEST = 2000  # characters
DEEPEST = 6  # blocks in one another

# --- What is left out ---------------------------------------------------------------------------
#
# A waiver is for the exact page of one case, so what the maintainer has approved to be different from
# Obsidian must not be in new notes. The library has its own tests for all of that.
# docs/obsidian-differences.md has the reasons, and what it is worth to find a rule below that says too
# little is a look at a difference that is none. One that says too much hides a mistake, so all of them
# only say what is surely there: a tag in code or an ordinary class is no reason.

# Names that the app acts on, and that the library therefore takes out of raw HTML. This is its list
# as of issue #322, which may still change before that is merged. Only these, and in this case.
CLASSES = frozenset("""audio-embed canvas-embed contains-task-list copy-code-button embed-title external-link file-embed file-embed-icon
file-embed-title footnote-backref footnote-link footnote-ref footnotes frontmatter image-embed inline-embed internal-embed internal-link
is-checked math math-block math-inline media-embed mermaid node-insert-event pdf-embed tag task-list-item task-list-item-checkbox
video-embed callout-body callout-title wikilink callout-abstract callout-bug callout-danger callout-example callout-failure callout-info
callout-note callout-question callout-quote callout-success callout-tip callout-todo callout-warning note-html ns-highlighted-code
editor-surface cm-lp-table-context-menu agent-notelink""".split())
CLASS_STARTS = ("svelte-",)
DATA = frozenset(f"data-{name}" for name in """callout-fold footnote-id footref heading highlight href task tooltip-position fold path target
note-target mode theme theme-switching tone""".split())
ID_STARTS = ("fn-", "fnref-", "__")
# These go with all that is in them, or leave only that.
ELEMENTS_LEFT_OUT = ("iframe", "form", "dialog", "svg", "math", "template", "noscript", "xmp", "plaintext")

# So many in one another are the most that the library shows. A note here is too short for the most callouts,
# as each needs a line with the marks of all around it, and for as many lists over several lines.
QUOTES, LISTS, LINKS, ELEMENTS = 400, 200, 100, 400
# A link that is not closed is approved to be different around more blocks than this.
BLOCKS_IN_LINK = 8

ATTRIBUTE = r"\s+([^\s\"'<>/=]+)(?:\s*=\s*(\"[^\"]*\"|'[^']*'|[^\s\"'=<>`]+))?"
ATTRIBUTES = re.compile(ATTRIBUTE)
TAG = re.compile(rf"<(/?)([a-z][a-z0-9-]*)((?:{ATTRIBUTE})*)\s*/?>", re.IGNORECASE)
# What hides HTML and links, and tags, which hide these. The first one that begins wins.
INLINE = re.compile(r"\\[!-/:-@\[-`{-~]|(?<!`)(?P<tick>`+)(?!`)(?:(?!\n[ \t>]*\n).)+?(?<!`)(?P=tick)(?!`)|%%.*?%%|\$\$.+?\$\$|"
                    r"\$(?![\s$])[^$\n]+?(?<![\s\\])\$(?!\d)|(?P<address>\]\([ \t]*<[^<>\n]*>)|<!--.*?(?:-->|\Z)|(?P<tag>" + re.sub(r"\((?!\?)", "(?:", TAG.pattern) + ")",
                    re.IGNORECASE | re.DOTALL)
QUOTE = re.compile(r"[ \t]{0,3}>[ \t]?")
MARKS_AROUND = re.compile(r"(?:[ \t]*(?:>|(?:[-+*]|\d{1,9}[.)])(?=[ \t]|$)|\[\^[^\]]*\]:))*")
ITEM = re.compile(r"[-+*]|\d[.)]|\]:")
FENCE = re.compile(r"([ \t]*)(`{3,}(?!.*`)|~{3,})(.*)")
RULE = re.compile(r"[ \t]*([-*_])(?:[ \t]*\1){2,}[ \t]*")
VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"}
HEADINGS = {f"h{number}" for number in range(1, 7)}
# Those that begin a block of HTML although the line does not have the whole tag, by CommonMark.
BLOCK_ELEMENTS = HEADINGS | set("""address article aside base basefont blockquote body caption center col colgroup dd details dialog dir div dl dt
fieldset figcaption figure footer form frame frameset head header hr html iframe legend li link main menu menuitem nav noframes ol optgroup
option p param pre script search section source style summary table tbody td textarea tfoot th thead title tr track ul""".split())
# Between two tags: what may end the element around the first one.
APART = re.compile(r"\n[ \t>]*\n|\n[ \t]*(?:[-+*>#]|\d+[.)])|\|")
HEADING_LINE = re.compile(r"^[ \t]{0,3}(?:>[ \t]?)*#{1,6}[ \t].*", re.MULTILINE)
# These cannot have blocks in them, or not directly.
NO_BLOCKS = HEADINGS | set("""b big button code del em font i ins kbd mark ol p pre s samp select small span strike strong sub summary sup table tbody
tfoot thead tr tt u ul""".split())
EMBED_OF_NOTE = re.compile(r"!\[\[(?![^\]|#\n]*\.(?!md\b)\w+[ \t]*[\]|#])[^\]\n]+\]\]", re.IGNORECASE)
# All that a library may leave in a dropdown.
CHOICES = {"option", "optgroup", "hr"}
BLANK = re.compile(r"\n[ \t]*\n")
IMAGE = re.compile(r"!\[([^\[\]]*)\](?:\(\s*([^\s()]*)|\[([^\[\]]*)\])?")
TO_FILE = re.compile(r"^[ \t>]*\[([^\[\]]+)\]:\s*<?file:", re.IGNORECASE | re.MULTILINE)
BASE = re.compile(r"!\[\[[^\[\]|#\n]*\.base[ \t]*(?:[|#][^\[\]\n]*)?\]\]|!\[[^\[\]]*\]\([^\s()]*\.base(?:#[^\s()]*)?\)", re.IGNORECASE)
# The properties that the library keeps: of text, colour, size and space.
STYLES = re.compile(r"color|background(?:-color)?|border(?:-(?:bottom|left|right|top))?(?:-(?:color|style|width))?|border-(?:collapse|radius|spacing)|"
                    r"font(?:-(?:family|size|style|variant|weight))?|letter-spacing|line-height|(?:margin|padding)(?:-(?:top|right|bottom|left))?|"
                    r"max-width|min-height|min-width|opacity|text-(?:align|decoration|indent|transform)|vertical-align|white-space|width|"
                    r"word-(?:break|spacing)", re.IGNORECASE)
# It keeps these only for elements such as images.
HEIGHTS, SIZED = re.compile(r"(?:max-)?height", re.IGNORECASE), ("img", "video")
# No url(), var() or calc(), no negative number, and nothing larger than a page.
VALUE = r"[a-z]+(?:-[a-z]+)*|#[0-9a-f]{3,8}|(?:rgb|hsl)a?\([\d\s.,%/]+\)|'[\w -]+'|\"[\w -]+\"|(?:\d+(?:\.\d+)?|\.\d+)(?:[a-z]+|%)?"
VALUES = re.compile(rf"\s*(?:{VALUE})(?:(?:\s+|\s*[,/]\s*)(?:{VALUE}))*\s*", re.IGNORECASE)
NUMBER = re.compile(r"(?<![\w#.-])(\d+(?:\.\d+)?|\.\d+)([a-z]*|%)", re.IGNORECASE)
UNITS = {"": 1, "px": 1, "em": 16, "rem": 16, "ex": 8, "ch": 8, "pt": 1.34, "pc": 16, "cm": 38, "mm": 3.8, "in": 96, "%": 9}
LARGEST = 900  # px, and so 100 %
# An address in angle brackets is no HTML.
HTML = re.compile(r"<(?![a-z][a-z0-9+.-]{1,31}:|[^\s<>@]+@)[a-z/!?]", re.IGNORECASE)
EMBED = re.compile(r"!\[\[")
# It waits for good for an embed of nothing but spaces. Others without an answer are only listed.
ENDLESS = re.compile(r"!\[\[[^\S\r\n]+[|\]]")
# No case may lead to a real place, also not when a change or the shrinking cuts an address short.
HOST = re.compile(r"(?:://(?:[^\s/@]*@)?|\bwww\.(?=[^\s.])|@)([^\s/:?#()\[\]<>|\"'`\\*]+)", re.IGNORECASE)
OUR_HOST = re.compile(r"(?:.*\.)?example(?:\.(?:com|org|net))?|.*\.(?:invalid|test)|192\.0\.2\.\d+", re.IGNORECASE)


def other_style(element, style):
    """Whether the library does not keep this style, or it is so close to the limit that nothing here can tell."""
    for part in style.split(";"):
        name, _, value = part.partition(":")
        if not part.strip():
            continue
        if not STYLES.fullmatch(name.strip()) and not (element in SIZED and HEIGHTS.fullmatch(name.strip())):
            return True
        if not VALUES.fullmatch(value) or any(float(number) * UNITS.get(unit.lower(), LARGEST + 1) > LARGEST
                                              for number, unit in NUMBER.findall(re.sub(r"'[^']*'|\"[^\"]*\"|\([^)]*\)", " ", value))):
            return True
    return False


def real_host(text):
    """Whether an address could be of somebody. A name without a dot is none."""
    for host in HOST.findall(text):
        host = host.rstrip(".,;:!_~=%$&^")
        if "." in host and not OUR_HOST.fullmatch(host):
            return True
    return False


def without_code(text):
    """The lines of a note, empty where they are properties or code, and what is written behind its fences."""
    lines, infos = re.split(r"\r\n?|\n", text.removeprefix("\ufeff")), []
    kept, start = [], 0
    if lines[0].rstrip() == "---" and "---" in (ends := [line.rstrip() for line in lines[1:]]):
        start = ends.index("---") + 2
        kept = [""] * start
    fence, items, before = None, False, True  # the open fence, whether there was an item, and whether code could begin
    for line in lines[start:]:
        if fence:
            mark, quotes, in_item = fence
            inside = line
            while quotes and (found := QUOTE.match(inside)):
                inside, quotes = inside[found.end():], quotes - 1
            if not quotes and not (in_item and inside.strip() and inside[0] not in " \t"):
                if (end := inside.strip()) and not end.strip(mark[0]) and len(end) >= len(mark):
                    fence = None
                kept.append("")
                continue
            fence = None  # what it was in has ended
        around = MARKS_AROUND.match(line)[0]
        items = items or bool(ITEM.search(around))
        rest = line[len(around):]
        is_code = before and not items and re.match(r" {4}| {0,3}\t", rest)
        found = FENCE.match(rest)
        if found and (items or len(found[1]) < 4) and not is_code:
            fence = found[2], around.count(">"), bool(ITEM.search(around))
            infos.append(found[3].strip())
        kept.append("" if fence or is_code else line)
        before = is_code or not rest.strip()
    return kept, infos


class Seen:
    """What of a note is there for sure: its text without code, comments and formulas, and the tags in it."""

    def __init__(self, text):
        lines, self.infos = without_code(text)
        self.tags = []  # (is it an end tag, name, attributes, where it begins and ends in `text`)
        parts, size = [], 0

        def add(part):
            nonlocal size
            parts.append(part)
            size += len(part)

        lines, at = "\n".join(lines), 0
        for found in INLINE.finditer(lines):
            add(lines[at:found.start()])
            at = found.end()
            if tag := found["tag"] and TAG.fullmatch(found[0]):
                attributes = {}
                for name, value in ATTRIBUTES.findall(tag[3]):
                    attributes.setdefault(name.lower(), value[1:-1] if value[:1] in ("'", '"') and value else value)
                self.tags.append((bool(tag[1]), tag[2].lower(), attributes, size, size + len(found[0])))
                add(found[0])
            elif found["address"]:
                add(found[0].replace("<", "").replace(">", ""))
            else:
                add("<!---->" if found[0].startswith("<!--") else "\0")
        add(lines[at:])
        self.text = "".join(parts)

    def starts(self):
        return [(name, attributes) for is_end, name, attributes, _, _ in self.tags if not is_end]

    def nested(self, places=()):
        """The names of the elements that are around each start tag, and it, as far as they are surely around it. Also
        for each of these places in the text, with nothing for the name."""
        around, last = [], 0
        for is_end, name, _, start, end in sorted([*self.tags, *((None, None, {}, at, at) for at in places)], key=lambda tag: tag[3]):
            if APART.search(self.text, last, start):
                around = []
            last = end
            if not name:
                yield around, None
                continue
            same = HEADINGS if name in HEADINGS else {name}
            if not is_end:
                yield around, name
                if name not in VOID:
                    around = [*around, name]
            elif places := [at for at, other in enumerate(around) if other in same]:
                around = around[:places[-1]]


def image_of_file(note):
    if any(name == "img" and attributes.get("src", "").strip().lower().startswith("file:") for name, attributes in note.starts()):
        return True

    def label(text):
        return " ".join(text.split()).lower()

    labels = {label(name) for name in TO_FILE.findall(note.text)}
    return any((address or "").lower().startswith("file:") or not address and label(other or shown) in labels
               for shown, address, other in IMAGE.findall(note.text))


def names_of_the_app(note):
    for _, attributes in note.starts():
        classes = attributes.get("class", "").split()
        if attributes.keys() & DATA or any(name in CLASSES or name.startswith(CLASS_STARTS) for name in classes):
            return True
    return False


def blank_in_quotes(note):
    """Whether an attribute in raw HTML has a value in quotes with a blank line in it. Only a block of HTML goes on
    over that, so for Obsidian, too, any other tag is none."""
    # Without the marks of quotes, which would end the tag.
    text = re.sub(r"^[ \t]*(?:>[ \t]*)+", "", note.text, flags=re.MULTILINE)

    def is_block(tag):
        line = text[text.rfind("\n", 0, tag.start()) + 1:tag.start()]
        return tag[2].lower() in BLOCK_ELEMENTS and not line[len(MARKS_AROUND.match(line)[0]):].strip()

    return any(BLANK.search(value) for tag in TAG.finditer(text) if is_block(tag) for _, value in ATTRIBUTES.findall(tag[3]))


def deepest_link(text):
    """How many links and images are in one another."""
    deepest, open_ones = 0, []
    for found in re.finditer(r"\[|\](?=([(\[])?)", text):
        if found[0] == "[":
            open_ones.append(0)
        elif open_ones:
            depth = open_ones.pop() + bool(found[1])
            deepest = max(deepest, depth)
            if open_ones:
                open_ones[-1] = max(open_ones[-1], depth)
    return deepest


def too_deep(note):
    """Whether something is so deep that the library stops there."""
    for line in note.text.split("\n"):
        around = MARKS_AROUND.match(line)[0]
        quotes = around.count(">")
        if quotes > QUOTES or len(around.replace(">", " ").split()) > LISTS and not RULE.fullmatch(line):
            return True
    return deepest_link(note.text) > LINKS or any(len(around) >= ELEMENTS for around, name in note.nested() if name not in VOID)


def heading_in_heading(note):
    """Whether a heading starts in another one, of HTML or of Markdown."""
    if any(name in HEADINGS and HEADINGS & {*around} for around, name in note.nested()):
        return True
    lines = [found.span() for found in HEADING_LINE.finditer(note.text)]
    return any(first < start < end for is_end, name, _, start, _ in note.tags if name in HEADINGS and not is_end for first, end in lines)


def link_in_link(note):
    """Whether a link starts in another one and in a table or marquee in that one."""
    return any(name == "a" and "a" in around and {"table", "marquee"} & {*around[around.index("a"):]} for around, name in note.nested())


def embed_in_invalid_html(note):
    """Whether a note is embedded in an element that cannot have blocks in it, or only in others such as cells. An
    embed in valid HTML is no reason, although it is near the same border."""
    places = [found.start() for found in EMBED_OF_NOTE.finditer(note.text)]
    return any(around and around[-1] in NO_BLOCKS for around, name in note.nested(places) if not name)


def open_link(note):
    """Whether a link is not closed around too many blocks. Only paragraphs count that nothing can be around."""
    links = [(is_end, attributes, start, end) for is_end, name, attributes, start, end in note.tags if name == "a"]
    if not links or links[-1][0] or "href" not in links[-1][1]:
        return False
    _, _, start, end = links[-1]
    if not re.fullmatch(r"\w.*|", note.text[note.text.rfind("\n", 0, start) + 1:start]):
        return False
    return sum(bool(re.match(r"[^\W\d_]", block)) for block in re.split(r"\n(?:[ \t]*\n)+", note.text[end:])[1:]) > BLOCKS_IN_LINK


# Every class with its rule, which gets the note as `Seen`. All of it is in docs/obsidian-differences.md. That
# broken HTML may look different where it would reach out of its place is no class: only the cases named there are.
APPROVED = {
    **{f"approved: {element}": lambda note, element=element: any(name == element for name, _ in note.starts()) for element in ELEMENTS_LEFT_OUT},
    "approved: style with other properties": lambda note: any(other_style(name, attributes.get("style", "")) for name, attributes in note.starts()),
    "approved: image with a file: address": image_of_file,
    "approved: rel": lambda note: any(name == "a" and "rel" in attributes for name, attributes in note.starts()),
    "approved: names of the app": names_of_the_app,
    "approved: id or name of the app": lambda note: any(attributes.get(which, "").startswith(ID_STARTS) for _, attributes in note.starts() for which in ("id", "name")),
    "approved: name of an image": lambda note: any(name == "img" and "name" in attributes for name, attributes in note.starts()),
    "approved: embedded base": lambda note: bool(BASE.search(note.text)),
    "approved: block with a base": lambda note: any(info.split()[:1] == ["base"] for info in note.infos),
    "approved: heading in a heading": heading_in_heading,
    "approved: link in a link with a table or marquee between": link_in_link,
    "approved: note embedded in invalid HTML": embed_in_invalid_html,
    "approved: select with more than choices": lambda note: any("select" in around and name not in CHOICES for around, name in note.nested()),
    "approved: link that is not closed around many blocks": open_link,
    "approved: quoted value over a blank line": blank_in_quotes,
    "approved: limit of nesting": too_deep,
}


class LeftOut:
    """How many texts were left out for each reason, with the shortest of them, so that somebody can see
    whether the reason is right. `found` can be written as JSON, and added again."""

    KEPT = 3

    def __init__(self):
        self.found = {}

    def add(self, reason, texts, count=1):
        before, kept = self.found.get(reason, (0, []))
        self.found[reason] = before + count, sorted({*kept, *texts}, key=lambda text: (len(text), text))[:self.KEPT]


def left_out(text, options):
    """The class of what a note has that must not be in it, or nothing."""
    note = Seen(text)
    for name, is_there in APPROVED.items():
        if is_there(note):
            return name
    if not options.get("html") and HTML.search(note.text):
        return "option: raw HTML"
    if not options.get("embeds") and EMBED.search(note.text):
        return "option: embeds"
    if ENDLESS.search(note.text):
        return "Obsidian never finishes it"
    if real_host(text):
        return "address of a real host"
    if len(text) > LONGEST:
        return "too long"
    if not text.strip():
        return "empty"
    return None


# --- The grammar --------------------------------------------------------------------------------

WORDS = """harbour ferry plank rope lamp seven tide a b c1 it's re-tie half/half 3.5 1st e.g. and or – … é ñandú
Straße ŞİŞ вода νερό 水 語 灯台 ماء מים น้ำ 🙂 👩‍🚀 é x_y a*b 2*3 snake_case_name""".split()
SPACES = (" ", " ", " ", " ", " ", "  ", "\t", "\u00a0", "\u3000", "\u2009", "\u200b")
MARKS = ("*", "**", "_", "__", "`", "``", "~~", "~", "==", "=", "$", "$$", "%%", "%", "[", "]", "[[", "]]", "(", ")", "|", "\\", "^",
         "^[", "[^1]", "#", ">", "- ", "1. ", "!", ":", "&", "<", "\n", "\n\n", "\r", "\r\n", "\t", "    ", "\u00a0", "\u3000", "\u200b",
         "\ufeff", "---", "```", "\u0301", "語", "^a1", ":::", "[x]")
NOTES = ("Harbour", "Old Mill", "deep/Well", "Well", "Ünder Café", "Harbour#Boats", "Harbour#Boats#Small boats", "Harbour#^crane",
         "Harbour#^nowhere", "Harbour.md", "../shared/Harbour", "harbour", "Mill alias", "Nowhere", "#Here", "#^a1", "", "lamp.png",
         "tone.wav", "a|b", "Harbour#", "shared/deep/Well", "Timetable.pdf", "Timetable.pdf#page=1", "beam.webm", "Bucket", "store/Bucket")
ADDRESSES = ("https://example.com", "http://example.org/a_b_c", "https://example.com/a(b)c", "HTTPS://EXAMPLE.COM/", "www.example.com",
             "mailto:lamp@example.com", "lamp@example.org", "https://example.com/?a=1&b=2#c", "obsidian://open?vault=a", "tel:+15550100",
             "https://example.com/水", "https://example.com.", "https://example.com/a\\_b", "ftp://example.org/x")
TARGETS = (*ADDRESSES, "Harbour.md", "<Old Mill.md>", "Old%20Mill", "#Here", "Harbour#Boats", "<>", "", "../shared/Harbour.md", "a b", "/x")
TAGS = ("#boat", "#boat/small", "#Boat", "#1", "#1a", "#a-b_c", "#水", "#boat/", "#", "##boat", "#🙂", "#a.b", "#é")
LANGUAGES = ("", "", "js", "python", "text", "c++", "mermaidx", "js {1}", "JS", "nosuch", "`", "md", "query")
FORMULAS = ("x^2", "a_b", r"\frac{1}{2}", " x ", "x ", "1", r"a\$b", "a*b*c", "", r"\text{a}", "x\ny", "{", "a|b")
DIAGRAMS = ("graph TD\n  a --> b", "flowchart LR\n  a[Lamp] --> b{Tide}", "pie\n  \"a\" : 1\n  \"b\" : 2", "sequenceDiagram\n  a->>b: *hi*", "graph TD",
            "no such", "", "\ngraph TD\n\n  a --> b\n", "graph LR\n  水 --> é")
CALLOUTS = ("note", "warning", "tip", "WARNING", "quote", "custom", "", "note|wide", "a b", "no-te", "todo")
PROPERTIES = ("a: 1", "tags: [boat, mill]", "tags: boat", "tags:\n  - boat\n  - 1", "aliases: [Lamp]", "alias: Lamp", "a: true", "a: null", "a:",
              "a: 2026-02-01", "a: 2026-02-01T10:00", "a: \"x\"", "a: 'it''s'", "a: |\n  x\n  y", "a: >-\n  x\n  y", "a: [1, {b: 2}]",
              "a: {b: 1}", "a: \"[[Harbour]]\"", "a: [[Harbour]]", "a: 1\na: 2", "cssclasses: wide", "# note", "a: .inf", "a: 0x1F", "a: 010",
              "a: 1_000", "a: ~", "? a\n: b", "a: &x 1\nb: *x", "a: !!str 1", "a: x: y", "- a", "a", "\"\": 1", "1: 2", "é: ü", "a: #x", "a : 1",
              "a: 1 # b", "a: yes", "a: 1e3", "a: -0", "publish: false", "a:\tb", "a: \"\\u00e9\"", "a:\n  b:\n    c: 1", "<<: {a: 1}", "...")
ENTITIES = ("&amp;", "&lt;", "&nbsp;", "&copy", "&copy;", "&#35;", "&#x2a;", "&#0;", "&nosuch;", "&hearts;")
TAGNAMES = ("b", "i", "u", "span", "kbd", "sub", "sup", "mark", "del", "div", "p", "details", "summary", "center", "table", "ul", "li", "pre",
            "h2", "custom-tag")


class Writer:
    """Writes one note. Every method takes how much deeper it may go."""

    def __init__(self, chance, options):
        self.chance, self.options = chance, options
        self.labels = 0

    def pick(self, choices):
        return choices[self.chance.randrange(len(choices))]

    def one_in(self, number):
        return self.chance.randrange(number) == 0

    def number(self, low, high):
        return self.chance.randint(low, high)

    def weighted(self, choices):
        return self.chance.choices(list(choices), list(choices.values()))[0]

    # Inline

    def words(self, _=0):
        return " ".join(self.pick(WORDS) for _ in range(self.number(1, 3)))

    def inline(self, deeper):
        """Most of the parts are next to each other without a space in between about every third time,
        which is where features meet."""
        text = ""
        for number in range(self.weighted({1: 4, 2: 4, 3: 3, 4: 1})):
            if number:
                text += "" if self.one_in(3) else self.pick(SPACES)
            text += self.words() if deeper <= 0 or self.one_in(3) else self.feature(deeper - 1)
        return text

    def feature(self, deeper):
        kinds = {self.emphasis: 7, self.code: 2, self.wikilink: 4, self.link: 4, self.address: 3, self.tag: 3, self.math: 2,
                 self.comment: 2, self.footnote: 3, self.escape: 2, self.stray: 2, self.line_break: 3}
        if self.options.get("html"):
            kinds[self.html] = 5
        if self.options.get("embeds"):
            kinds[self.embed] = 4
        return self.weighted(kinds)(deeper)

    def emphasis(self, deeper):
        mark = self.pick(("*", "**", "_", "__", "***", "~~", "==", "~", "**", "=="))
        end = self.pick(("", "*", "_", mark + " ")) if self.one_in(8) else mark
        inside = self.inline(deeper)
        if self.one_in(10):
            inside = self.pick((" " + inside, inside + " ", ""))
        return mark + inside + end

    def code(self, _):
        mark = self.pick(("`", "`", "``", "```"))
        inside = self.pick((self.words(), "*a*", " a ", "[[Harbour]]", "`", "a\nb", "$x$", "%%", "|", "\\", "#boat", "a\\|b"))
        return mark + inside + (self.pick(("", "``")) if self.one_in(8) else mark)

    def wikilink(self, deeper):
        note = self.pick(NOTES)
        if self.one_in(3):
            note += self.pick(("|", "\\|")) + (self.inline(deeper) if self.one_in(2) else self.words())
        return "[[" + note + (self.pick(("]", "", "\n]]")) if self.one_in(10) else "]]")

    def embed(self, deeper):
        return "!" + self.wikilink(deeper) if self.one_in(2) else f"![{self.words()}]({self.pick(NOTES).replace(' ', '%20')})"

    def label(self):
        return self.pick(("a", "A", "boat", "Old Mill", "*a*", "1", "ß", "a b", "a  b"))

    def link(self, deeper):
        picture = "!" if self.one_in(5) else ""
        shown = self.inline(deeper) if self.one_in(2) else self.words()
        if picture:
            shown += self.pick(("", "", "|100", "|100x50", "|a", "\\|20"))
        target = self.pick(ADDRESSES if picture else TARGETS)
        title = self.pick(("", "", "", ' "a"', " 'a \"b\"'", " (a)", ' "a', '"a"'))
        after = self.weighted({f"({target}{title})": 6, f"[{self.label()}]": 3, "[]": 1, "": 2, f"( {target} )": 1, f"({target}": 1,
                               f"\n({target})": 1})
        return f"{picture}[{shown}]{after}"

    def address(self, _):
        address = self.pick(ADDRESSES)
        return self.weighted({address: 5, f"<{address}>": 3 if ":" in address or "@" in address else 0, f"({address})": 1,
                              address + self.pick((",", ".", "*", "**", "_", "~~", "|", ")", "==", "'", "%%", "]", "`")): 3})

    def tag(self, _):
        return self.pick(TAGS)

    def math(self, _):
        mark = self.pick(("$", "$", "$$"))
        return mark + self.pick(FORMULAS) + ("" if self.one_in(8) else mark)

    def comment(self, deeper):
        return "%%" + self.pick(("", " ", "\n")) + self.inline(deeper) + ("" if self.one_in(6) else "%%")

    def footnote(self, deeper):
        if self.one_in(2):
            return f"[^{self.pick(('1', '2', 'a', 'A', 'long name', '水', '1', ''))}]"
        return "^[" + self.inline(deeper) + ("" if self.one_in(8) else "]")

    def escape(self, _):
        return self.pick(ENTITIES) if self.one_in(2) else "\\" + self.pick(tuple("*_[]()#|$%=~`\\!<>&^-+.a:\"")) + self.pick(("", "a"))

    def stray(self, _):
        return self.pick([mark for mark in MARKS if "\n" not in mark and "\r" not in mark])

    def line_break(self, _):
        return self.pick(("\n", "\n", "  \n", "\\\n", " \n", "\t\n", "   \n  "))

    def html(self, deeper):
        name = self.pick(TAGNAMES)
        attribute = self.pick(("", "", "", ' title="a"', " id=a", ' style="color: red"', " hidden", ' dir="rtl"', " TITLE='*a*'"))
        return self.weighted({f"<{name}{attribute}>{self.inline(deeper)}</{name}>": 5, f"<{name}{attribute}>": 2, f"</{name}>": 1,
                              "<br>": 2, "<br/>": 1, "<!-- a -->": 2, "<!--": 1, '<img src="https://example.com/a.png" alt="a">': 1,
                              '<a href="https://example.com">a</a>': 2, "<hr>": 1, "<b": 1})

    # Blocks. Each is a list of lines without their endings.

    def line(self, deeper=2):
        """A run of text that stays in one line, as titles and cells do."""
        return re.sub(r"[\r\n]+", " ", self.inline(deeper))

    def blocks(self, deeper, many=3):
        lines = []
        for number in range(self.number(1, many)):
            if number and not self.one_in(3):
                lines += [self.pick(("", "", "", " ", "\t"))] * self.weighted({1: 6, 2: 2, 3: 1})
            lines += self.block(deeper)
        return lines

    def block(self, deeper):
        kinds = {self.paragraph: 8, self.heading: 4, self.rule: 2, self.table: 3, self.fence: 3, self.indented: 1, self.formula: 2,
                 self.hidden: 2, self.definition: 2, self.block_id: 2, self.diagram: 1}
        if deeper > 0:
            kinds |= {self.quote: 4, self.callout: 4, self.items: 8, self.note_at_end: 3}
        if self.options.get("html"):
            kinds[self.html_block] = 4
        return self.weighted(kinds)(deeper - 1)

    def paragraph(self, _):
        lines = "\n".join(self.inline(3) for _ in range(self.number(1, 2))).split("\n")
        if self.one_in(6):
            lines[-1] += self.pick((" ^a1", " ^a-b", "^a1", " ^a1 ", " ^a_1", " ^A1", " ^"))
        return [self.pick(("", "", "", "", " ", "   ", "\t", "    ")) + line for line in lines]

    def heading(self, _):
        if self.one_in(4):
            return [self.line(), self.pick(("===", "---", "-", "=", "--- ", "   ---", "- -"))]
        after = self.pick(("", "", "", " #", " ##  ", "#", " ^a1", " \\#"))
        text = "Here" if self.one_in(4) else self.line()
        return ["#" * self.weighted({1: 3, 2: 4, 3: 2, 6: 1, 7: 1}) + self.pick((" ", " ", " ", "", "  ", "\t", "\u00a0")) + text + after]

    def rule(self, _):
        return [self.pick(("---", "***", "___", "- - -", " ---", "--- ", "-----", "* * *", "--", "***a", "    ---"))]

    def fence(self, _):
        mark = self.pick(("```", "~~~", "````", " ```"))
        inside = [self.pick((self.words(), "", "  a", "\ta", "```", "# a", "- a", "> a", "%%", "[^1]", "a ^a1", "$$"))
                  for _ in range(self.number(0, 3))]
        end = [] if self.one_in(6) else [self.pick((mark, mark, mark, mark + " ", mark + "`", mark + " a", "   " + mark))]
        return [mark + self.pick(LANGUAGES), *inside, *end]

    def diagram(self, _):
        mark = self.pick(("```", "```", "~~~", "````"))
        language = self.pick(("mermaid", "mermaid", "mermaid", "mermaid ", " mermaid", "Mermaid", "mermaid a"))
        return [mark + language, *self.pick(DIAGRAMS).split("\n"), *([] if self.one_in(8) else [mark])]

    def indented(self, _):
        return [self.pick(("    ", "\t", "     ", "  \t")) + self.words() for _ in range(self.number(1, 3))]

    def formula(self, _):
        inside = self.pick(FORMULAS)
        return self.weighted({f"$$\n{inside}\n$$": 5, f"$${inside}$$": 2, f"$$\n{inside}": 1, f"$$ {inside}\n$$ a": 1, f"$$\n\n{inside}\n$$": 1}).split("\n")

    def hidden(self, _):
        return ["%%", *self.line(1).split("\n"), *([""] if self.one_in(3) else []), *([] if self.one_in(5) else ["%%" + self.pick(("", "", " a"))])]

    def definition(self, _):
        target, title = self.pick(TARGETS), self.pick(("", "", ' "a"', "\n'a'", ' "a" b', "\n\"a\nb\""))
        return f"[{self.label()}]:{self.pick((' ', ' ', '', '  ', chr(10)))}{target}{title}".split("\n")

    def block_id(self, _):
        return [self.pick(("^a1", "^a1", "^b-2", " ^a1", "^a1 ", "^a 1", "^", "^水", "^a1 a"))]

    def table(self, _):
        width = self.number(1, 3)

        def row():
            cells = [self.line(1) for _ in range(width + (self.pick((-1, 1)) if self.one_in(6) else 0))]
            text = " | ".join(cells)
            return self.weighted({f"| {text} |": 6, text: 1, f"|{text}": 1, f"| {text} | a": 1})

        rule = "|".join(self.pick(("---", ":--", "--:", ":-:", " --- ", "-", ":", "")) if self.one_in(5) else " --- " for _ in range(width))
        lines = [row(), rule if self.one_in(6) else f"|{rule}|", *(row() for _ in range(self.number(0, 3)))]
        return [*([self.line()] if self.one_in(6) else []), *lines, *([self.line()] if self.one_in(6) else [])]

    def quote(self, deeper):
        mark = self.pick(("> ", "> ", "> ", ">", " > ", ">  ", ">\t"))
        lines = self.blocks(deeper)
        lazy = self.one_in(4)
        return [line if lazy and number and self.one_in(2) else mark.rstrip(" \t") if not line and self.one_in(2) else mark + line
                for number, line in enumerate(lines)]

    def callout(self, deeper):
        title = f"[!{self.pick(CALLOUTS)}]" + self.pick(("", "", "-", "+", " -")) + (" " + self.line() if self.one_in(2) else "")
        mark = self.pick(("> ", "> ", "> ", ">", ">  "))
        body = self.blocks(deeper) if not self.one_in(4) else []
        return [mark + title, *(mark + line for line in body)]

    def items(self, deeper):
        ordered = self.one_in(3)
        start, mark = self.pick((1, 1, 1, 0, 2, 9, 99)), self.pick((".", ".", ")")) if ordered else self.pick(("-", "-", "*", "+"))
        lines = []
        for number in range(self.number(1, 3)):
            if self.one_in(8):
                mark = self.pick((")", ".")) if ordered else self.pick(("-", "*", "+"))
            first = f"{start + number}{mark}" if ordered else mark
            task = self.pick(("[ ] ", "[x] ", "[X] ", "[/] ", "[] ", "[-]", "[ ]", "[?] ", "[xx] ")) if self.one_in(4) else ""
            inside = self.blocks(deeper, 2) if self.one_in(2) else self.inline(2).split("\n")
            gap = self.pick((" ", " ", " ", " ", "  ", "\t", "     ", "\u00a0"))
            around = self.pick((" " * (len(first) + 1), " " * (len(first) + 1), "    ", "\t", "  ", " ", ""))
            lines += [first + gap + task + inside[0], *(around + line if line.strip() else line for line in inside[1:])]
            if self.one_in(4):
                lines.append("")
            elif self.one_in(10):
                lines.append("")
                lines.append("")
        return lines

    def note_at_end(self, deeper):
        name = self.pick(("1", "2", "a", "A", "long name", "水", "", "1 "))
        inside = self.blocks(deeper, 2) if self.one_in(2) else self.inline(2).split("\n")
        around = self.pick(("    ", "    ", "\t", "  ", ""))
        return [f"[^{name}]:{self.pick((' ', ' ', '', '  '))}{inside[0]}", *(around + line if line else line for line in inside[1:])]

    def html_block(self, deeper):
        name = self.pick(TAGNAMES)
        inside = self.blocks(min(deeper, 1), 2)
        gap = [""] if self.one_in(2) else []
        return [f"<{name}>", *gap, *inside, *gap, *([] if self.one_in(5) else [f"</{name}>"])]

    def properties(self):
        lines = [line for _ in range(self.number(0, 3)) for line in self.pick(PROPERTIES).split("\n")]
        start = self.pick(("---", "---", "---", "---", "--- ", "----", " ---", "\ufeff---"))
        return [start, *lines, *([] if self.one_in(8) else [self.pick(("---", "---", "---", "--- ", "...", "----", "---a"))])]

    def note(self):
        lines = self.properties() if self.one_in(5) else []
        if lines and self.one_in(2):
            lines.append("")
        lines += self.blocks(self.number(1, DEEPEST), self.weighted({1: 2, 2: 4, 3: 3, 5: 1}))
        return with_endings(lines, self)


def with_endings(lines, writer):
    ending = writer.weighted({"\n": 12, "\r\n": 2, "\r": 1})
    text = "\n".join(lines).replace("\n", ending)
    if ending == "\n" and writer.one_in(20):
        at = [match.start() for match in re.finditer("\n", text)]
        if at:
            place = writer.pick(at)
            text = text[:place] + writer.pick(("\r", "\r\n")) + text[place + 1:]
    text += writer.weighted({ending: 6, "": 3, ending * 2: 1, " ": 1, "\n \n": 1})
    return ("\ufeff" if writer.one_in(30) else "") + text


# --- Changes of notes ---------------------------------------------------------------------------

def change(text, chance, others):
    """One change, as a slip of the hand or of the clipboard would make it."""
    lines = re.split(r"(?<=\n)|(?<=\r)(?!\n)", text)
    pick = lambda choices: choices[chance.randrange(len(choices))]  # noqa: E731
    one, two = chance.randrange(len(lines)), chance.randrange(len(lines))
    at = chance.randrange(len(text) + 1)
    match chance.randrange(9):
        case 0:
            del lines[one]
        case 1:
            lines.insert(two, lines[one])
        case 2:
            lines[one], lines[two] = lines[two], lines[one]
        case 3:
            other = pick(others)
            return pick((text + pick(("", "\n", "\n\n")) + other, other + text, text[:at] + other + text[at:]))
        case 4:
            before = pick((" ", "  ", "    ", "\t", "> ", "- ", "1. ", "    ", "# ", "| "))
            until = pick((one + 1, one + 1, len(lines)))
            lines[one:until] = [before + line for line in lines[one:until]]
        case 5:
            lines[one] = lines[one].lstrip(pick((" \t", " \t>", " ", " \t>-*+")))
        case 6 | 7:
            return text[:at] + pick(MARKS) + text[at:]
        case 8:
            return text[:at] + text[at + chance.randint(1, 4):]
    return "".join(lines)


def sources(corpus=CORPUS):
    """The texts to change. Those that are no UTF-8 or too long are of no use."""
    texts = []
    for name in SOURCES:
        for path in sorted((corpus / name).rglob("*.md")):
            try:
                text = path.read_bytes().decode()
            except UnicodeDecodeError:
                continue
            if "\0" not in text and 0 < len(text) <= LONGEST and "shared" not in path.relative_to(corpus).parts:
                texts.append(text)
    return texts


# --- All of it ----------------------------------------------------------------------------------

class Generator:
    def __init__(self, seed, options, texts=None):
        self.seed, self.options = seed, options
        texts = sources() if texts is None else texts
        # Otherwise most changes of a note with raw HTML would only be thrown away.
        self.sources = [text for text in texts if not left_out(text, options)]
        self.left_out = LeftOut()
        known = [pathlib.Path(__file__).read_bytes(), json.dumps(options, sort_keys=True).encode(), json.dumps(self.sources).encode()]
        self.sha256 = hashlib.sha256(b"\0".join(hashlib.sha256(part).digest() for part in known)).hexdigest()

    def draft(self, chance, number):
        if number % 2 and self.sources:
            text = self.sources[chance.randrange(len(self.sources))]
            for _ in range(chance.randint(1, 4)):
                text = change(text, chance, self.sources)
            return text
        writer = Writer(chance, self.options)
        text = writer.note()
        if writer.one_in(4):
            text = change(text, chance, [text])
        return text

    def note(self, number):
        """What comes out with something that has to be left out is drawn again, and counted."""
        attempt = 0
        while True:
            chance = random.Random(f"{self.seed}/{number}/{attempt}")
            text = self.draft(chance, number)
            reason = left_out(text, self.options)
            if not reason:
                return text
            self.left_out.add(reason, [text])
            attempt += 1
