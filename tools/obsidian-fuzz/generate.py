"""Makes notes that Obsidian and a parser may read differently.

One half is from a grammar, which puts every feature into every other one. The other half are
changed notes of the corpus. With the option `usual_html` all are from another grammar, of HTML as people write it, and
with `usual` from a third, of ordinary notes. What a note is depends on the seed, its number, the options, this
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
# Only what may not be asked, or what the options do without. These look at the text alone, so they may say too
# much, as for a tag in code. What the maintainer has approved to be different from Obsidian is asked like all
# else, and notesmith-parity decides by Obsidian's page, see crates/notesmith-parity/src/approved_page.rs.

# An address in angle brackets is no HTML.
HTML = re.compile(r"<(?![a-z][a-z0-9+.-]{1,31}:|[^\s<>@]+@)[a-z/!?]", re.IGNORECASE)
# Nor is one of a link. Only the ordinary notes know that, so that older rounds stay as they were.
TARGET = re.compile(r"""(?<=\]\()<[^<>\n]*>(?=\)|[ \t]+(?:"[^"\n]*"|'[^'\n]*')[ \t]*\))""")
EMBED = re.compile(r"!\[\[")
# It waits for good for an embed of nothing but spaces. Others without an answer are only listed.
ENDLESS = re.compile(r"!\[\[[^\S\r\n]+[|\]]")
# No case may lead to a real place, also not when a change or the shrinking cuts an address short.
HOST = re.compile(r"(?:://(?:[^\s/@]*@)?|\bwww\.(?=[^\s.])|@)([^\s/:?#()\[\]<>|\"'`\\*]+)", re.IGNORECASE)
OUR_HOST = re.compile(r"(?:.*\.)?example(?:\.(?:com|org|net))?|.*\.(?:invalid|test)|192\.0\.2\.\d+", re.IGNORECASE)


def real_host(text):
    """Whether an address could be of somebody. A name without a dot is none."""
    for host in HOST.findall(text):
        host = host.rstrip(".,;:!_~=%$&^")
        if "." in host and not OUR_HOST.fullmatch(host):
            return True
    return False


class LeftOut:
    """How many texts there were for each reason, with the shortest of them, so that somebody can see
    whether the reason is right. `found` can be written as JSON, and added again."""

    KEPT = 3

    def __init__(self):
        self.found = {}

    def add(self, reason, texts, count=1):
        before, kept = self.found.get(reason, (0, []))
        self.found[reason] = before + count, sorted({*kept, *texts}, key=lambda text: (len(text), text))[:self.KEPT]


def left_out(text, options):
    """Why nothing may be asked about this text, or nothing."""
    if not options.get("html") and HTML.search(TARGET.sub("", text) if options.get("usual") else text):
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


PICTURES = ("lamp.png", "lamp.png", "https://example.com/boat.png", "https://example.com/a/tide.svg", "../shared/lamp.png")
PAGES = ("https://example.com", "https://example.com/tide?day=1&amp;port=2", "http://example.org/a#b", "#here", "mailto:lamp@example.com", "Harbour.md")
STYLES = ("color: red", "text-align: center", "text-align:center;", "background-color: #eef; padding: 8px; border-radius: 4px", "font-size: 80%",
          "border: 1px solid #888; padding: 0.5em 1em", "width: 50%", "float: right; margin-left: 1em", "display: flex; gap: 10px", "flex: 1",
          "max-width: 300px", "border-left: 4px solid orange; padding-left: 10px;", "display: none", "white-space: pre", "margin: 0 auto",
          "color: rgb(10, 20, 30)", "font-family: monospace", "text-decoration: underline", "columns: 2", "background: yellow")
CLASSES = ("box", "wide", "note", "two-columns", "left col-6", "center")


class UsualHtml(Writer):
    """Writes a note with HTML as people write it by hand or paste it, almost always right: with one line for each tag, or
    all in one, indented or not, with blank lines around Markdown or without any."""

    # Text

    def some(self, *choices):
        return self.pick(choices)

    def plain(self):
        return " ".join(self.pick(WORDS[:20]) for _ in range(self.number(1, 4)))

    def attributes(self, *choices, often=2):
        """None as a rule, or one or two of these and of those that any element can have."""
        if not self.one_in(often):
            return ""
        some = [self.pick((*choices, *choices, f'class="{self.pick(CLASSES)}"', f'style="{self.pick(STYLES)}"', f'id="{self.some("tide", "a-1", "top")}"',
                           'title="tide table"', 'dir="rtl"', 'lang="de"', "hidden" if self.one_in(4) else 'align="center"'))
                for _ in range(self.weighted({1: 3, 2: 1}))]
        some = [one for number, one in enumerate(some) if one.split("=")[0] not in {other.split("=")[0] for other in some[:number]}]
        if self.one_in(12):
            some = [one.replace('"', "'") if self.one_in(2) or " " in one else one.replace('"', "") for one in some]
        return "".join(" " + one for one in some)

    def wrapped(self, name, inside, *attributes, often=4):
        return f"<{name}{self.attributes(*attributes, often=often)}>{inside}</{name}>"

    def picture(self):
        size = self.some("", "", ' width="100"', ' width="120" height="80"', ' height="40"', ' width="50%"', ' align="right"', ' style="width: 60px"')
        end = self.some(">", ">", " />", "/>")
        return f'<img src="{self.pick(PICTURES)}"{self.some("", " alt=" + chr(34) + self.plain() + chr(34))}{size}{end}'

    def anchor(self, inside=None):
        more = self.some("", "", "", ' target="_blank"', ' title="to the harbour"', ' rel="nofollow"', ' class="button"')
        return f'<a href="{self.pick(PAGES)}"{more}>{inside or self.phrase(0)}</a>'

    def formatted(self):
        name = self.some("b", "strong", "i", "em", "u", "s", "del", "ins", "mark", "small", "big", "sub", "sup", "code", "span", "span", "font", "q", "cite",
                         "var", "samp", "tt", "bdi", "label")
        attributes = {"font": ('color="red"', 'size="2"', 'color="#336699"'), "del": ('datetime="2026-01-02"',)}.get(name, ())
        return self.wrapped(name, self.phrase(0), *attributes, often=1 if name in ("span", "font") else 8)

    def phrase(self, deeper=1):
        """Text in one line, as it stands in HTML, where Markdown works as well if nothing is around it that begins a block. Links
        are only where nothing is around them that could be a link."""
        parts = []
        for _ in range(self.weighted({1: 5, 2: 3, 3: 1})):
            parts.append(self.weighted({
                self.plain: 8, self.formatted if deeper > 0 else self.plain: 5,
                lambda: "+".join(f"<kbd>{key}</kbd>" for key in self.some(("Ctrl", "C"), ("Alt", "Shift", "7"), ("Enter",), ("⌘", "K"))): 2,
                lambda: self.some("H<sub>2</sub>O", "x<sup>2</sup>", "1<sup>st</sup>", "a<sub>i</sub><sup>2</sup>"): 2,
                lambda: f'<abbr title="{self.plain()}">{self.some("HW", "LW", "e.g.")}</abbr>': 1,
                self.anchor if deeper > 0 else self.plain: 2, self.picture: 1,
                lambda: self.some("&nbsp;", "&mdash;", "&lt;b&gt;", "&copy;", "&#9875;", "<br>", "<br/>", "<br />", "<wbr>", "<!-- later -->"): 2,
                lambda: self.some("**lamp**", "*tide*", "`rope`", "[[Harbour]]", "[boat](Harbour.md)", "==seven==", "~~old~~", "#boat", "$x^2$",
                                  "https://example.com", "![lamp](lamp.png)", "[^1]", "%%hidden%%"): 2,
                lambda: f'<time datetime="2026-01-02">{self.plain()}</time>': 1,
                lambda: self.some('<a id="tide"></a>', '<a name="tide"></a>') if deeper > 0 else self.plain(): 1,
                lambda: "<ruby>水<rt>mizu</rt></ruby>": 1,
                lambda: self.some("![[lamp.png]]", "![[lamp.png|100]]", "![[Harbour]]", "![[Harbour#Boats]]"): 1 if self.options.get("embeds") else 0})())
        return self.some(" ", " ", " ", "").join(parts)

    # Blocks

    def around(self, name, inside, *attributes, often=3):
        """An element around some lines, in one of the ways to write that."""
        start, end = f"<{name}{self.attributes(*attributes, often=often)}>", f"</{name}>"
        if self.one_in(40):
            start, end = start.replace(name, name.upper(), 1), end.upper()
        way = self.weighted({"lines": 5, "indented": 4, "tight": 3, "blank": 1})
        if way == "tight" and len(inside) < 4 and all(inside):
            return [start + "".join(line.strip() for line in inside) + end]
        if way == "indented" and all(inside):
            space = self.some("  ", "  ", "    ", "\t")
            return [start, *(space + line for line in inside), end]
        gap = [""] if way == "blank" else []
        return [start, *gap, *inside, *gap, end]

    def markdown(self, deeper):
        """Between blank lines, so that it is read as Markdown."""
        lines = [""]
        for _ in range(self.weighted({1: 3, 2: 2, 3: 1})):
            lines += self.weighted({
                lambda: [self.phrase()]: 4,
                lambda: [f"- {self.phrase()}" for _ in range(self.number(1, 3))]: 3,
                lambda: [f"{number}. {self.plain()}" for number in range(1, self.number(2, 4))]: 1,
                lambda: ["- [ ] rope", "- [x] lamp"]: 1,
                lambda: ["| a | b |", "|---|---|", f"| {self.phrase(0)} | {self.plain()} |"]: 2,
                lambda: ["```js", "let a = 1 < 2;", "", "// <b>", "```"]: 2,
                lambda: ["#" * self.number(2, 4) + " " + self.plain()]: 2,
                lambda: ["> " + self.plain()]: 1,
                lambda: ["> [!tip] " + self.plain(), "> " + self.phrase()]: 1,
                lambda: ["$$", "a^2", "$$"]: 1,
                lambda: self.element(deeper - 1): 2 if deeper > 0 else 0})()
            lines.append("")
        return lines

    def content(self, deeper):
        """What is in a container: more HTML, or Markdown."""
        if deeper > 0 and self.one_in(2):
            return self.element(deeper - 1)
        return self.markdown(deeper) if self.one_in(2) else [self.phrase() for _ in range(self.weighted({1: 4, 2: 1}))]

    def element(self, deeper):
        kinds = {self.grid: 5, self.fold: 3, self.centered: 3, self.box: 4, self.figure: 2, self.terms: 1, self.listing: 3, self.section: 1,
                 self.lines: 2, self.code_block: 1, self.media: 1, self.remark: 1, self.title: 1}
        return self.weighted(kinds)(deeper)

    def grid(self, _):
        """A table. Often it is alone in what is around it."""
        width = self.number(1, 3)

        def cell(name):
            inside = self.phrase() if not self.one_in(8) else "".join(line.strip() for line in self.listing(0))
            return self.wrapped(name, inside if not self.one_in(12) else "", 'align="right"', 'colspan="2"', 'rowspan="2"', 'width="30%"', 'valign="top"',
                            'scope="row"', "nowrap", 'bgcolor="#eeeeee"', often=6)

        def row(name="td"):
            cells = [cell("th" if name == "th" or number == 0 and self.one_in(8) else "td") for number in range(width)]
            return [f"<tr>{''.join(cells)}</tr>"] if self.one_in(2) else ["<tr>", *("  " + one for one in cells), "</tr>"]

        body = [line for _ in range(self.number(1, 2)) for line in row()]
        rows = self.weighted({"body": 4, "head": 3, "parts": 2})
        if rows == "head":
            body = row("th") + body
        elif rows == "parts":
            body = ["<thead>", *row("th"), "</thead>", "<tbody>", *body, "</tbody>", *(["<tfoot>", *row(), "</tfoot>"] if self.one_in(4) else [])]
        if self.one_in(6):
            body = [f"<caption>{self.phrase()}</caption>", *body]
        elif self.one_in(8):
            body = [f'<colgroup><col width="40%">{"<col>" * (width - 1)}</colgroup>', *body]
        attributes = ('border="1"', 'width="100%"', 'cellpadding="4"', 'cellspacing="0"')
        if self.one_in(3):
            table = [f"<table{self.attributes(*attributes)}>{''.join(line.strip() for line in body)}</table>"]
        else:
            space = self.some("", "", "  ", "    ")
            table = [f"<table{self.attributes(*attributes)}>", *(space + line for line in body), "</table>"]
        if self.one_in(2):
            # A `p` cannot have one, but is seen.
            around = self.weighted({"div": 6, "center": 3, "details": 2, "section": 1, "figure": 1, "p": 1})
            if self.one_in(3):  # nothing at all is beside it
                table[0] = f"<{around}{self.attributes('align=' + chr(34) + 'center' + chr(34))}>{table[0]}"
                table[-1] += f"</{around}>"
                return table
            return self.around(around, table, 'align="center"')
        return table

    def fold(self, deeper):
        summary = self.wrapped("summary", self.some(self.phrase(), self.plain(), f"<b>{self.plain()}</b>", f"<h3>{self.plain()}</h3>", f"<code>{self.plain()}</code>"), often=12)
        inside = self.content(deeper)
        start = "<details open>" if self.one_in(4) else f"<details{self.attributes(often=10)}>"
        if self.one_in(3):
            return [start + summary, *inside, "</details>"]
        return [start, summary, *([""] if self.one_in(2) and inside[0] else []), *inside, "</details>"]

    def centered(self, _):
        """The head of a README: pictures and links, in the middle."""
        parts = []
        for _ in range(self.number(1, 4)):
            parts.append(self.weighted({
                self.picture: 3, lambda: self.anchor(self.picture()): 4, self.anchor: 2, lambda: "<br>": 1, self.phrase: 2,
                lambda: f"<b>{self.plain()}</b>": 1, lambda: f"<em>{self.plain()}</em>": 1, lambda: "&bull;": 1, lambda: "·": 1})())
        name = self.some("p", "p", "p", "div", "div", "h1", "center")
        start = "<center>" if name == "center" else f'<{name} align="{self.some("center", "center", "right")}">'
        if self.one_in(3):
            return [f"{start}{self.some('', ' ').join(parts)}</{name}>"]
        space = self.some("  ", "  ", "", "    ")
        return [start, *(space + part for part in parts), f"</{name}>"]

    def box(self, deeper):
        if self.one_in(4):
            columns = [line for _ in range(2) for line in self.around("div", [self.phrase()], 'style="flex: 1"', 'class="column"', often=1)]
            return self.around("div", columns, 'style="display: flex"', 'class="columns"', often=1)
        if self.one_in(5):
            return self.around("p", [self.phrase() for _ in range(self.number(1, 3))], often=2)
        return self.around(self.some("div", "div", "div", "section", "aside", "blockquote", "center"), self.content(deeper), often=2)

    def figure(self, deeper):
        inside = self.weighted({lambda: [self.picture()]: 4, lambda: [self.anchor(self.picture())]: 1, lambda: self.code_block(deeper): 1,
                                lambda: self.grid(0): 1, lambda: ["", "![lamp](lamp.png)", ""]: 1})()
        caption = f"<figcaption>{self.phrase()}</figcaption>"
        return self.around("figure", [caption, *inside] if self.one_in(5) else [*inside, caption])

    def terms(self, _):
        return self.around("dl", [line for _ in range(self.number(1, 3))
                                  for line in (f"<dt>{self.phrase()}</dt>", *(f"<dd>{self.phrase()}</dd>" for _ in range(self.number(1, 2))))])

    def listing(self, deeper):
        name = self.some("ul", "ul", "ol")
        attributes = ('type="a"', 'start="3"', "reversed") if name == "ol" else ('type="square"',)
        lines = []
        for _ in range(self.number(1, 3)):
            inside = self.some(self.phrase(), self.phrase(), f"<p>{self.phrase()}</p>", f'<input type="checkbox"{self.some("", " checked", " disabled")}> {self.plain()}')
            if deeper > 0 and self.one_in(4):
                lines += [f"<li>{inside}", *("  " + line for line in self.listing(deeper - 1)), "</li>"]
            else:
                # The end is left out by many, and may be.
                lines.append(f"<li{self.attributes(often=15)}>{inside}{'' if self.one_in(8) else '</li>'}")
        return self.around(name, lines, *attributes, often=6)

    def section(self, deeper):
        name = self.some("section", "article", "header", "footer", "main", "address", "nav")
        return self.around(name, [f"<h2>{self.plain()}</h2>", *self.content(deeper)])

    def lines(self, _):
        """Without anything around them."""
        return [self.some(self.phrase() + "<br>", self.phrase(), self.phrase(), "<br>", "<hr>", "<hr/>", '<br clear="all">', self.picture())
                for _ in range(self.number(1, 3))]

    def code_block(self, _):
        text = self.some("let a = 1;", "a &lt; b", "one\n  two\n\nthree", "\ntide", "*no emphasis*", "<b>bold</b>")
        return self.some(f"<pre>{text}</pre>", f"<pre>\n{text}\n</pre>", f"<pre><code>{text}\n</code></pre>",
                         f'<pre><code class="language-js">{text}</code></pre>', f'<pre lang="js">{text}</pre>').split("\n")

    def media(self, _):
        return self.some(['<video src="beam.webm" controls></video>'], ['<audio controls src="tone.wav"></audio>'],
                         ['<video width="320" controls>', '  <source src="https://example.com/a.webm" type="video/webm">', "  No video.", "</video>"],
                         ["<picture>", '  <source media="(prefers-color-scheme: dark)" srcset="https://example.com/dark.png">', "  " + self.picture(), "</picture>"],
                         ['<iframe width="560" height="315" src="https://example.com/embed/a" allowfullscreen></iframe>'],
                         [f'<progress value="3" max="10"></progress> {self.plain()}'], ["<button>Press</button>"])

    def remark(self, _):
        return self.some(["<!-- to do: check the times -->"], ["<!--", "  old text", "  *not shown*", "-->"], ["<!-- one", "", "two -->"], ["<!-- a --><!-- b -->"],
                         [f"<!-- {self.plain()} --> {self.plain()}"])

    def title(self, _):
        level = self.number(1, 4)
        return [self.some(self.wrapped(f"h{level}", self.phrase(), 'align="center"', often=2), "#" * level + " " + self.phrase(),
                          f'{"#" * level} <a id="tide"></a>{self.plain()}', f'{"#" * level} {self.plain()} {self.picture()}')]

    def flat(self, deeper):
        """Some element in one line, as it has to be in a cell."""
        return " ".join(line.strip() for line in self.element(deeper) if line.strip()).replace("|", "")

    def within(self):
        """HTML inside of a block of Markdown."""
        lines = self.element(1)
        first, other = self.weighted({("> ", "> "): 3, ("- ", "  "): 3, ("1. ", "   "): 1, ("- [ ] ", "  "): 1, ("[^1]: ", "    "): 1, ("- rope\n  ", "  "): 1,
                                      ("> [!note] Tide\n> ", "> "): 3, ("- rope\n\n  ", "  "): 1, ("- > ", "  > "): 1})
        return "\n".join((first if not number else other if line or ">" in other else "") + line for number, line in enumerate(lines)).split("\n")

    def cells(self):
        return ["| a | b |", "|---|:-:|", *(f"| {self.phrase().replace('|', '')} | {self.weighted({self.phrase: 2, lambda: self.flat(0): 1})().replace('|', '')} |"
                                             for _ in range(self.number(1, 2)))]

    def note(self):
        lines = []
        for number in range(self.weighted({1: 3, 2: 4, 3: 3, 4: 1})):
            if number:
                # Nearly always a blank line, but without one a block of HTML goes on.
                lines += [""] * self.weighted({0: 1, 1: 8, 2: 1})
            lines += self.weighted({lambda: self.element(2): 8, self.within: 2, self.cells: 1, lambda: [self.phrase()]: 2,
                                    lambda: [f"## {self.plain()}"]: 1, lambda: [f"- {self.phrase()}" for _ in range(2)]: 1})()
        text = "\n".join(lines)
        if self.one_in(5):
            text = self.slip(text)
        if "[^1]" in text and "[^1]:" not in text:
            text += "\n\n[^1]: rope"
        return text.replace("\n", "\r\n" if self.one_in(12) else "\n") + self.some("", "\n", "\n")

    def slip(self, text):
        """One mistake in the HTML, as it is made by hand."""
        tags = list(re.finditer(r"</?([a-z][a-z0-9]*)[^<>]*>", text))
        if not tags:
            return text
        one, two = sorted((self.pick(tags), self.pick(tags)), key=lambda tag: tag.start())
        ends = [tag for tag in tags if tag[0].startswith("</")]
        start, end = one.span()
        match self.number(0, 7):
            case 0 | 1 if ends:  # no end
                start, end = self.pick(ends).span()
                return text[:start] + text[end:]
            case 2:  # no start, or a tag too few
                return text[:start] + text[end:]
            case 3 if two.start() >= end:  # two of them the wrong way round
                return text[:start] + two[0] + text[end:two.start()] + one[0] + text[two.end():]
            case 4:  # the same once more
                return text[:end] + one[0] + text[end:]
            case 5 if '"' in one[0]:  # no quote
                at = start + self.pick([match.start() for match in re.finditer('"', one[0])])
                return text[:at] + text[at + 1:]
            case 6:  # no `>`
                return text[:end - 1] + text[end:]
            case _:  # a blank line in the middle, or one less
                return text.replace("\n\n", "\n", 1) if "\n\n" in text and self.one_in(2) else text[:end] + "\n\n" + text[end:]


# --- Ordinary notes -----------------------------------------------------------------------------

THINGS = ("the harbour", "a rope", "the old lamp", "our boat", "the tide table", "one plank", "the ferry", "her bucket", "a crane", "the pier", "his chart")
DOINGS = ("needs paint", "is late again", "was moved to the shed", "has to be checked", "came back on Monday", "costs more than last year", "will do for now",
          "broke in the storm", "is where we left it", "smells of tar")
WHENS = ("at 10:30", "on 2026-02-01", "in the morning", "before noon", "since May", "twice a week", "by 5 p.m.", "from 9–11", "(as always)", "for ~10 days")
NAMES = ("Anker", "Möwe", "T. Lund", "Dr. Voss", "the crew", "nobody")
HEADINGS = ("Notes", "To do", "2026-02-01", "1. Harbour", "Boats & ropes", "What's next?", "Q&A", "Tide: low", "Here", "Links", "Step 2 - Paint", "`rope()`", "Costs (in €)",
            "The *old* pier", "[[Harbour]]", "C#", "Week 5 #boat", "水と灯台")
# Each with its language. Nothing here is from anywhere else.
CODES = (("js", "const tide = (a, b) => a * b;\nif (tide(1, 2) > 1 && !done) {\n  log(`high ${tide}`);\n}"),
         ("python", "# not a heading\ndef tide(a, *rest, **more):\n    return a[0] % 2 == 1  # not a comment\n\n\nprint(\"\"\"x\"\"\")"),
         ("bash", "$ cd ~/boats && ls -la | grep 'rope'\nexport LAMP=$HOME/lamp   # $5"), ("sh", "cat *.txt \\\n  > all.txt"),
         ("json", "{\n  \"boats\": [\"a\", \"b\"],\n  \"tide\": null\n}"), ("yaml", "---\nname: lamp\nlist:\n  - rope\n---"), ("css", ".boat > a { color: #fff; }"),
         ("sql", "select * from boats where name = 'a_b';"), ("diff", "- old rope\n+ new rope\n@@ -1 +1 @@"), ("", "one\n\n  two\n\n\n\tthree"), ("", "+---+\n| a |\n+---+"),
         ("md", "# Title\n\n- [ ] *task*\n\n> [!note]"), ("tex", "\\begin{a}\n$x$ % rest\n\\end{a}"), ("text", "[[Harbour]] #boat ^a1 %% x %%"),
         ("rust", "fn tide<'a>(x: &'a str) -> u8 { x[0] }"), ("ts", "let a: Array<number> = [];"), ("query", "tag:#boat"), ("python title=\"a.py\"", "x = 1"))
LINED = ("\\begin{aligned}\na &= b + c \\\\\n  &= d\n\\end{aligned}", "\\begin{bmatrix}\n1 & 0 & t \\\\\n0 & 1 & 2t\n\\end{bmatrix}", "\\sum_{i=0}^{n} x_i^2", "a = b\n\n+ c",
         "\\begin{cases}\nx & x > 0 \\\\\n-x & \\text{else}\n\\end{cases}", "\\frac{a_1}{b_1} * c", "r = 7 - \\frac{t}{3} \\tag{1}", "% rest\nx")
SHORT = ("x^2", "a_1 + b_1", "\\alpha", "O(n)", "\\frac{1}{2}", "x < y", "\\{a, b\\}", "f'(x)", "a \\cdot b", "n!", "\\text{if } a_i", "\\$5")
CHARTS = ("graph TD\n    A[Harbour] --> B{Tide?}\n    B -->|high| C(Boat)\n    B -->|low| D((Wait))\n\n    class A,C internal-link;", "sequenceDiagram\n    A->>+B: Ready?\n    B-->>-A: Yes",
          "flowchart LR\n    a[\"the *old* pier\"] -.-> b", "gantt\n    title Repairs\n    section Pier\n    Planks :a1, 2026-02-01, 3d", "pie title Ropes\n    \"new\" : 3\n    \"old\" : 7",
          "classDiagram\n    Boat <|-- Ferry\n    Boat : +name", "stateDiagram-v2\n    [*] --> Low\n    Low --> High")
TITLES = ("note", "abstract", "summary", "tldr", "info", "todo", "tip", "hint", "important", "success", "check", "done", "question", "help", "faq", "warning", "caution",
          "attention", "failure", "fail", "missing", "danger", "error", "bug", "example", "quote", "cite", "NOTE", "Tip", "recipe")
FIELDS = ("title: Tide table", "title: \"Tide: low\"", "tags:\n  - boat\n  - project/pier", "tags: [boat, pier]", "tags: boat, pier", "tags:\n- boat", "aliases:\n  - Pier\n  - The old pier",
          "aliases: []", "cssclasses:\n  - wide", "date: 2026-02-01", "created: 2026-02-01T09:30:00", "updated: 2026-02-01 09:30", "done: false", "rating: 4.5", "year: 2026", "status: open",
          "author: \"[[Harbour]]\"", "related:\n  - \"[[Harbour]]\"\n  - \"[[Old Mill|the mill]]\"", "url: https://example.com/a?b=c#d", "description: >\n  A long text\n  over two lines.",
          "publish: true", "permalink: pier", "cover: lamp.png", "tag: boat", "alias: Pier", "cssclass: wide", "time: 10:30", "empty:", "version: 1.10", "phone: +15550100",
          "note: 'It''s late'", "place:\n  name: Pier\n  number: 3", "# for later")


class UsualNote(Writer):
    """Writes a note as people write it in Markdown, almost always right: headings, text of some lines, lists in lists, tables, code, and
    all that the public help of Obsidian names, each in the ways that are usual."""

    def __init__(self, chance, options):
        super().__init__(chance, options)
        self.space = self.pick(("\t", "\t", "  ", "    "))  # as the editor has it

    def sentence(self):
        text = f"{self.pick(THINGS)} {self.pick(DOINGS)}"
        if self.one_in(2):
            text += " " + self.pick(WHENS)
        if self.one_in(3):
            joint = self.pick((", and ", ", but ", " – ", "; ", " (see ", " because ", " / ", "... "))
            text += joint + self.piece() + (")" if "(" in joint else "")
        elif self.one_in(2):
            text += self.pick((" ", " ", ": ", ", ")) + self.piece()
        elif self.one_in(3):
            text = self.piece() + " " + text
        if not self.one_in(5) and text[0].islower() and text.split(" ")[0].isalpha():
            text = text[0].upper() + text[1:]
        return text + self.pick((".", ".", ".", ".", "!", "?", "", ":", "...", ".)" if "(" in text and ")" not in text else "."))

    def plain(self):
        return self.pick((self.pick(THINGS), self.pick(DOINGS), self.pick(NAMES), self.pick(WHENS)))

    def piece(self):
        """One thing in the middle of a text."""
        return self.weighted({
            self.marked: 8, self.inner_link: 5, self.outer_link: 4, self.typed: 5,
            lambda: "`" + self.pick(("rope()", "a_b", "npm run tide", "C:\\boats\\a", "**", "x | y" if self.one_in(4) else "x", "$HOME", "[[a]]", "#fff", "--all")) + "`": 3,
            lambda: "``a ` b``": 1, lambda: f"${self.pick(SHORT)}$": 2,
            lambda: self.pick(("#boat", "#boat/small", "#to-do", "#2026/02", "#läufer", "#boat_2")): 3,
            lambda: self.pick(("[^1]", "[^tide]", "^[A note in the text.]", "^[See [[Harbour]], p. 3.]")): 2,
            lambda: self.pick(("%%check this%%", "%% to do: *times* %%")): 1,
            lambda: "![[" + self.embedded() + "]]" if self.options.get("embeds") else self.plain(): 1,
            lambda: self.pick(("<br>", "<u>rope</u>", "<kbd>Ctrl</kbd>", "x<sup>2</sup>", "<mark>tide</mark>", "<!-- later -->", "&nbsp;")) if self.options.get("html") else "&nbsp;": 1})()

    def marked(self):
        text = self.plain()
        return self.pick((f"**{text}**", f"**{text}**", f"*{text}*", f"_{text}_", f"__{text}__", f"***{text}***", f"___{text}___", f"~~{text}~~", f"=={text}==", f"**{text}:**", f"**{text}**:",
                          f"=={self.pick('🔴🟠🟡🟢🔵🟣🟥🟧🟨🟩🟦🟪')}{text}==", f"**{text} _{self.plain()}_**", f"*{text}* **{self.plain()}**", f"**\"{text}\"**", f"(*{text}*)", f"**{text}**'s",
                          f"==**{text}**==", f"~~*{text}*~~", f"**[[Harbour]]**", f"*{text}*, _{self.plain()}_", f"**`{text}`**", f"**#boat**", f"\"*{text}*\""))

    def inner_link(self):
        return self.pick(("[[Harbour]]", "[[Harbour]]", "[[Old Mill|the mill]]", "[[Harbour#Boats]]", "[[Harbour#Boats|the boats]]", "[[Harbour#Boats#Small boats]]", "[[#Here]]", "[[#^a1]]",
                          "[[Harbour#^crane]]", "[[deep/Well]]", "[[Nowhere yet]]", "[[2026-02-01]]", "[[Timetable.pdf]]", "[[Harbour.md]]", "[the mill](Old%20Mill.md)",
                          "[the mill](<Old Mill.md>)", "[boats](Harbour.md#Boats)", "[Harbour](Harbour)", "[[Harbour]]s", "[[##Boats]]", "[[^^crane]]", "[[Tide chart.canvas]]",
                          "[[Boats.base]]", "[[Harbour|**bold** name]]", "[[Harbour#Boats|Harbour > Boats]]", "[here](#Here)"))

    def outer_link(self):
        return self.pick(("https://example.com", "https://example.com/a_b/c-d?x=1&y=2#z", "[site](https://example.com)", "[site](https://example.com \"The site\")", "www.example.com",
                          "<https://example.com/tide>", "lamp@example.com", "[mail](mailto:lamp@example.com)", "(https://example.com)", "https://example.com/a_(b)", "https://example.com,",
                          "[a [b] c](https://example.com)", "[site][1]", "[vault](obsidian://open?vault=Pier&file=Old%20Mill.md)", "[vault](<obsidian://open?vault=Pier&file=Old Mill.md>)",
                          "![lamp](https://example.com/lamp.png)", "![lamp|100x50](https://example.com/lamp.png)", "![100](https://example.com/lamp.png)", "[**site**](https://example.com)",
                          "[![lamp](https://example.com/lamp.png)](https://example.com)", "http://localhost:3000/a", "[call](tel:+15550100)"))

    def typed(self):
        """What is meant as it stands there, though it has signs of Markdown in it."""
        return self.pick(("$5 and $10", "$20", "5 * 3 * 2 = 30", "2^10", "a_b_c", "snake_case and more_case", "~10 m", "10%", "50% of 20%", "1/2", "C++", "C#", "A&B", "R&D", "x > y", "a <= b", "a >= b",
                          "->", "=>", "<-", "--", "---x", ":smile:", ":)", "🙂", "№ 5", "#1", "# 1", "[x]", "[1]", "[sic]", "[ ]", "(c)", "@anker", "key:: value", "[due:: 2026-02-01]", "{{date}}",
                          "\\*not bold\\*", "1\\.", "\\#boat", "\\[[Harbour]]", "“quoted”", "‘it’s’", "it's", "\"5'10\"\"", "e.g.", "i.e.,", "etc.", "3.5", "1,000", "10–12", "**", "*", "_", "=", "==", "|", "a|b", "\\", "C:\\boats",
                          "~/boats", "`", "x = y", "a == b", "!important", "![", "?!", "100€", "5°C", "½", "×", "水", "灯台です。", "вода", "ماء", "\u00a0", "—", "* * *x", "_ _", "^2", "H~2~O", "x^2^", "+1", "-1", "T_1", "*.md", "**/*.md", "/path/to/", "&", "&c."))

    def embedded(self):
        return self.pick(("lamp.png", "lamp.png|100", "lamp.png|100x50", "lamp.png|the lamp", "lamp.png|the lamp|100", "lamp.png#invert", "lamp.png#invert|100", "Harbour", "Harbour#Boats", "Harbour#^crane", "Harbour#^tide",
                          "deep/Well", "Tasks", "Nowhere yet", "tone.wav", "beam.webm", "Timetable.pdf#page=1", "Timetable.pdf#height=200", "Tide chart.canvas", "store/Bucket", "Harbour|the harbour"))

    def text(self, most=4):
        return " ".join(self.sentence() for _ in range(self.number(1, most)))

    def cut(self, text):
        """In lines of one width, wherever that ends, as an editor or a mail does it."""
        width, lines = self.number(30, 80), [""]
        for word in text.split(" "):
            if lines[-1] and len(lines[-1]) + len(word) >= width:
                lines.append(word)
            else:
                lines[-1] += (" " if lines[-1] else "") + word
        return lines

    # Blocks

    def prose(self, _):
        way = self.weighted({"one": 6, "cut": 3, "lines": 3})
        if way == "one":
            lines = [self.text()]
        elif way == "cut":
            lines = self.cut(self.text(5))
        else:
            lines = [self.sentence() + self.pick(("", "", "", "  ", " ", "\\")) for _ in range(self.number(2, 4))]
        if self.one_in(10):
            lines[-1] = lines[-1].rstrip(" \\") + self.pick((" ^a1", " ^lamp-and-rope", " ^3f2a1b"))
        return lines

    def title(self, _):
        if self.one_in(15):
            return [self.plain(), self.pick(("===", "---", "======="))]
        return ["#" * self.weighted({1: 3, 2: 8, 3: 6, 4: 2, 5: 1, 6: 1}) + " " + (self.pick(HEADINGS) if not self.one_in(4) else self.sentence()) + self.pick(("", "", "", "", "", " ", " ##", " ^a1"))]

    def items(self, deeper, first=None):
        """A list, or a list in a list, each with the mark and the indentation that belongs to it."""
        kind = first or self.weighted({"-": 8, "*": 3, "+": 1, "1.": 4, "1)": 1, "task": 5})
        # An editor puts tabs, people two or four spaces. Below `1.` it takes three.
        space = self.space if not self.one_in(10) else self.pick(("\t", "  ", "    "))
        if space == "  " and kind in ("1.", "1)"):
            space = "   "
        apart = self.one_in(8)
        start = self.pick((1, 1, 1, 1, 0, 3, 9))
        lines = []
        for number in range(self.number(1, 5)):
            mark = {"1.": f"{start + (0 if self.one_in(20) else number)}.", "1)": f"{start + number})", "task": f"- [{self.pick('  xxX/-?!>')}]"}.get(kind, kind)
            inside = self.pick((self.sentence, self.plain, self.piece, lambda: f"**{self.plain()}**: {self.sentence()}", lambda: f"{self.plain()} - {self.plain()}"))()
            lines.append(f"{mark} {inside}".rstrip() if not self.one_in(40) else mark + " ")
            more = []
            if deeper > 0 and self.one_in(5):
                more = self.items(deeper - 1)
            elif self.one_in(8):
                more = [self.sentence() for _ in range(self.number(1, 2))]
            elif self.one_in(10):
                more = ["", *self.weighted({self.prose: 3, self.program: 3, self.quoted: 1, self.box: 2, self.grid: 1, self.formula: 1})(0), *([""] if self.one_in(2) else [])]
            elif self.one_in(25):
                more = ["^a1"]
            lines += [space + line if line else line for line in more]
            if apart:
                lines.append("")
        return lines[:-1] if apart else lines

    def grid(self, _):
        width = self.number(2, 4)
        if self.one_in(12):  # as the app inserts it
            return ["|     " * width + "|", "| --- " * width + "|", *["|     " * width + "|"] * self.number(1, 2)]

        def cell():
            inside = self.pick((self.plain, self.plain, self.piece, self.marked, self.inner_link, lambda: str(self.number(0, 500)), lambda: "", lambda: self.pick(("✅", "-", "n/a", "`a`"))))()
            return inside.replace("|", "\\|")

        rows = [[cell() for _ in range(width)] for _ in range(self.number(2, 5))]
        rows.insert(1, [self.pick(("---", "---", "---", ":--", "--:", ":-:", ":---:", "-")) for _ in range(width)])
        way = self.weighted({"bars": 6, "wide": 4, "tight": 1, "bare": 1})
        if way == "wide":
            wide = [max(3, *(len(row[at]) for row in rows)) for at in range(width)]
            rows = [[one.ljust(wide[at]) if number != 1 else one.replace("---", "-" * wide[at], 1) for at, one in enumerate(row)] for number, row in enumerate(rows)]
        if way == "bare":
            return [" | ".join(row) for row in rows]
        return ["|" + "|".join(row) + "|" if way == "tight" else "| " + " | ".join(row) + " |" for row in rows]

    def program(self, _):
        language, text = self.pick([(language, text) for language, text in CODES if self.options.get("html") or not HTML.search(text)])
        mark = self.pick(("```", "```", "```", "```", "~~~", "````"))
        if language == "md" and self.one_in(2):
            mark, text = "````", text + "\n\n```js\nx\n```"
        return [mark + language, *text.split("\n"), mark]

    def quoted(self, deeper):
        inside = self.prose(0) if self.one_in(2) else self.content(deeper - 1)
        lines = [f"> {line}" if line or self.one_in(6) else ">" for line in inside]
        if self.one_in(4):
            lines += [">", f"> {self.pick(('— ', chr(92) + '- ', '-- ', '- '))}{self.pick(NAMES)}"]
        return lines

    def box(self, deeper):
        title = f"[!{self.pick(TITLES)}]" + self.pick(("", "", "", "-", "+")) + self.pick(("", " " + self.plain(), " " + self.sentence(), " " + self.piece()))
        return ["> " + title, *(f"> {line}" if line else ">" for line in (self.content(deeper - 1) if not self.one_in(10) else []))]

    def content(self, deeper):
        lines = []
        for number in range(self.weighted({1: 5, 2: 3, 3: 1})):
            kinds = {self.prose: 5, self.items: 5, self.program: 1, self.formula: 1, self.grid: 1, self.box: 3 if deeper > 0 else 0, self.quoted: 1 if deeper > 0 else 0}
            lines += ([""] if number and not self.one_in(3) else []) + self.weighted(kinds)(max(deeper, 0))
        return lines

    def formula(self, _):
        text = self.pick(LINED)
        return f"$${text}$$".split("\n") if self.one_in(4) else ["$$", *text.split("\n"), "$$"]

    def chart(self, _):
        return ["```mermaid", *self.pick([text for text in CHARTS if self.options.get("html") or not HTML.search(text)]).split("\n"), "```"]

    def shown(self, _):
        """An embed that stands alone."""
        return [f"![[{self.embedded()}]]"] if self.options.get("embeds") else [f"![{self.plain()}](https://example.com/lamp.png)"]

    def remark(self, _):
        return self.pick((["%%", self.sentence(), "%%"], ["%%", "", *self.items(0), "", "%%"], [f"%% {self.sentence()} %%"]))

    def other(self, _):
        return self.pick(([self.pick(("---", "---", "***", "___", "* * *", "- - -", "_ _ _"))], ["^a1"], ["tags: #boat #pier"], ["due:: 2026-02-01", "by:: [[Harbour]]"], ["    " + self.plain(), "    " + self.plain()],
                          ["#boat #pier"], ["Rope, 20 m  ", "Lamp oil\\", "Two planks"], ["2019. That winter the pier froze."], ["- [ ]"], ["+ 5 is more"], ["#no heading"]))

    def fields(self):
        if self.one_in(12):
            return ["---", "{", '  "tags": ["boat"],', f'  "done": {self.pick(("false", "true", "null", "1.5"))}', "}", "---"]
        some = {field.split(":")[0]: field for field in self.chance.sample(FIELDS, self.number(1, 5))}  # each name once
        return ["---", *(line for field in some.values() for line in field.split("\n")), "---"]

    def note(self):
        lines = self.fields() + ([""] if self.one_in(2) else []) if self.one_in(3) else []
        before = None
        for number in range(self.weighted({3: 2, 4: 3, 5: 3, 6: 2, 7: 1})):
            kinds = {self.prose: 8, self.title: 5, self.items: 7, self.grid: 2, self.program: 2, self.quoted: 2, self.box: 3, self.formula: 1, self.chart: 1, self.shown: 2, self.remark: 1, self.other: 2}
            block = self.weighted(kinds)
            # A block needs no blank line where another begins by itself, and many leave it out.
            if number and not (before == self.title and self.one_in(2) or self.one_in(6)):
                lines += [""] * self.weighted({1: 12, 2: 1})
            lines += block(3)
            if block in (self.items, self.quoted, self.box, self.grid) and self.one_in(10):
                lines += ["", "^a1", ""]
            before = block
        text = "\n".join(lines)
        for sign, meant in (("[^1]", "[^1]: The first note."), ("[^tide]", "[^tide]: The second, with *more*.\n  \n  - in it"), ("[site][1]", "[1]: https://example.com \"Site\"")):
            if sign in text and not self.one_in(10):
                text += "\n\n" + meant
        ending = "\r\n" if self.one_in(8) else "\n"
        text = text.replace("\n", ending) + self.weighted({ending: 6, "": 3, ending * 2: 1})
        if self.one_in(5):
            text = slip_of_hand(text, self.chance)
        return text


def slip_of_hand(text, chance):
    """One small mistake: a sign too few or too many, a line lost or a blank line."""
    signs = [match.start() for match in re.finditer(r"[*_`~=$\[\]()|>#%-]", text)]
    lines = re.split(r"(?<=\n)", text)
    one = chance.randrange(len(lines))
    match chance.randrange(5):
        case 0 | 1 if signs:
            at = chance.choice(signs)
            return text[:at] + text[at + 1:]
        case 2 if signs:
            at = chance.choice(signs)
            return text[:at] + text[at] + text[at:]
        case 3:
            del lines[one]
        case _:
            lines.insert(one, "\n")
    return "".join(lines)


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
        if self.options.get("usual_html"):
            return UsualHtml(chance, self.options).note()
        if self.options.get("usual"):
            return UsualNote(chance, self.options).note()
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
