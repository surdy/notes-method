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

# What is left out, and why. A waiver is for the exact page of one case, so what the maintainer
# has approved to be different from Obsidian must not be in new notes. The library has its own
# tests for all of that. docs/obsidian-differences.md has the reasons.
APPROVED = {
    "approved: iframe": r"<\s*/?\s*iframe",
    "approved: form": r"<\s*/?\s*form\b",
    "approved: dialog": r"<\s*/?\s*dialog",
    "approved: style with other properties": None,  # see other_style
    "approved: image with a file: address": r"file\s*:",
    "approved: rel": r"\brel\s*=",
    "approved: names of the app": r"\bclass\s*=|\bdata-[a-z]|<input\b[^>]*checkbox",
    "approved: id or name with __": r"\b(?:id|name)\s*=\s*[\"']?\s*__",
    "approved: name of an image": r"<\s*img\b[^>]*\bname\s*=",
    "approved: svg": r"<\s*/?\s*svg",
    "approved: math": r"<\s*/?\s*math",
    "approved: template": r"<\s*/?\s*template",
    "approved: noscript": r"<\s*/?\s*noscript",
    "approved: xmp": r"<\s*/?\s*xmp",
    "approved: plaintext": r"<\s*/?\s*plaintext",
    "approved: embedded base": r"\.base",
    "undecided: block with a base": r"(?:`{3}|~{3})\s*base",
    "approved: quoted value over a blank line": None,  # see blank_in_quotes
    "approved: limit of nesting": None,  # see too_deep
}
# A start tag up to its end, or to where a quote is not closed.
START_TAG = re.compile(r"<[a-z](?:[^>\"']|\"[^\"]*\"|'[^']*')*", re.IGNORECASE)
QUOTED = re.compile(r"=\s*(\"[^\"]*\"|'[^']*')")
BLANK = re.compile(r"\n[ \t]*\n")
# So many in one another are the most that the library shows. In titles there are fewer callouts than elsewhere.
QUOTES, LISTS, CALLOUTS_DEEP, LINKS, ELEMENTS = 400, 200, 133, 100, 400
STYLE = re.compile(r"\bstyle\s*=\s*(\"[^\"]*\"|'[^']*'|[^\s>]*)", re.IGNORECASE)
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


def other_style(text):
    """Whether a note has a style that the library does not keep, or that is so close to the limit
    that nothing here can tell."""
    for style in STYLE.finditer(text):
        value = style[1]
        value = value[1:-1] if len(value) > 1 and value[0] == value[-1] and value[0] in "\"'" else value
        element = re.findall(r"<\s*([a-z][^\s/>]*)", text[:style.start()], re.IGNORECASE)
        sized = element and element[-1].lower() in SIZED
        for part in value.split(";"):
            name, _, value = part.partition(":")
            if not part.strip():
                continue
            if not STYLES.fullmatch(name.strip()) and not (sized and HEIGHTS.fullmatch(name.strip())):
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


def blank_in_quotes(text):
    """Whether an attribute in raw HTML has a value in quotes with a blank line in it."""
    text = re.sub(r"\r\n?", "\n", text)
    text = re.sub(r"^[ \t]*(?:>[ \t]*)+", "", text, flags=re.MULTILINE)  # of quotes, which would end the tag
    return any(BLANK.search(value) for tag in START_TAG.findall(text) for value in QUOTED.findall(tag))


def too_deep(text):
    """Whether something could be so deep that the library stops there."""
    lines = re.split(r"[\r\n]", text)
    quotes = max(line.count(">") for line in lines)
    lists = max(len(re.findall(r"(?:[-+*]|\d[.)])(?=[ \t])", line)) for line in lines)
    links = deepest = 0
    for char in text:
        links += (char == "[") - (char == "]" and links > 0)
        deepest = max(deepest, links)
    return (quotes >= (CALLOUTS_DEEP if "[!" in text else QUOTES) or lists >= LISTS or deepest >= LINKS
            or len(re.findall(r"<[a-zA-Z]", text)) >= ELEMENTS)


BY_RULE = {"approved: style with other properties": other_style, "approved: quoted value over a blank line": blank_in_quotes,
           "approved: limit of nesting": too_deep}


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
    for name, pattern in APPROVED.items():
        if BY_RULE[name](text) if pattern is None else re.search(pattern, text, re.IGNORECASE):
            return name
    if not options.get("html") and HTML.search(text):
        return "option: raw HTML"
    if not options.get("embeds") and EMBED.search(text):
        return "option: embeds"
    if ENDLESS.search(text):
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
LANGUAGES = ("", "", "js", "python", "text", "c++", "mermaidx", "js {1}", "JS", "nosuch", "`", "md")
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
