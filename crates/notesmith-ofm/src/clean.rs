//! Makes the HTML of a note safe, in the page as a browser would get it.
//!
//! The writer puts it on the page as it stands and says where. [`clean`] reads the page as a browser does and
//! writes a new one. Two rules keep it safe:
//!
//! - **What is not of the writer is never copied as a tag.** Each tag that starts in HTML of the note is written anew,
//!   from the lists of what is allowed: elements in `open.rs`, attributes and schemes here, styles in `style.rs`. In
//!   its values `<`, `>`, `&` and `"` are escaped, and so is each other `<`.
//! - **No end tag is there without a start**, and at the end nothing is open. So a note cannot close what is around the
//!   page.
//!
//! Written from the HTML standard, 13.2.5 "Tokenization", and by the captures. The lists were not taken from another
//! program.

use crate::Refusal;
use crate::chars::is_white_space;
use crate::entity::{self, Rules, decoded, is_in_entity, open_end};
use crate::footnote::Number;
use crate::html::{
    COPY_BUTTON, Html, is_letter_from_right, is_program, length_shown, move_back, without_blanks,
};
use crate::maths;
use crate::moved;
use crate::open::{self, Element, Elements, End, Insertion};
use crate::source::{Steps, offset};
use crate::style::Style;
use std::borrow::Cow;
use std::ops::Range;

/// More of them on one tag are left out. Each is compared with all before it.
const MOST_ATTRIBUTES: usize = 64;

/// What an image, a sound or a video may load. None of them runs a program, whatever is in it.
const MEDIA: [&str; 3] = ["http", "https", "data"];

/// Classes that a note cannot have.
const CLASSES: [&str; 51] = [
    // The writer writes them, and by them the viewer and the styles know what is of Notesmith.
    "audio-embed",
    "canvas-embed",
    "contains-task-list",
    "copy-code-button",
    "embed-title",
    "external-link",
    "file-embed",
    "file-embed-icon",
    "file-embed-title",
    "footnote-backref",
    "footnote-link",
    "footnote-ref",
    "footnotes",
    "frontmatter",
    "image-embed",
    "inline-embed",
    "internal-embed",
    "internal-link",
    "is-checked",
    "math",
    "math-block",
    "math-inline",
    "media-embed",
    "mermaid",
    "node-insert-event",
    "pdf-embed",
    "tag",
    "task-list-item",
    "task-list-item-checkbox",
    "video-embed",
    // `NoteViewer.svelte`: a click opens a note, or folds a callout, of which the rest is not shown. `callout` itself is
    // only a colour as long as nothing in it can be folded, and `raw-html/` has a note with it.
    "callout-body",
    "callout-title",
    "wikilink",
    // `NoteViewer.svelte`: these look like a callout.
    "callout-abstract",
    "callout-bug",
    "callout-danger",
    "callout-example",
    "callout-failure",
    "callout-info",
    "callout-note",
    "callout-question",
    "callout-quote",
    "callout-success",
    "callout-tip",
    "callout-todo",
    "callout-warning",
    // `safe-html.ts`: the styles of a note are for what is in it.
    "note-html",
    // `code-highlighting.ts` and `app.css`: code that has its colours.
    "ns-highlighted-code",
    // `mode-default.css`, `mode-high-contrast.css` and `split.css`: other colours for all that is in it.
    "editor-surface",
    // `live-preview.ts`: the menu of a table, looked for in the whole window and removed.
    "cm-lp-table-context-menu",
    // `ChatMessage.svelte`: a link to a note.
    "agent-notelink",
];
/// How a class cannot start. Svelte gives such a one to all that a component has styles for.
const CLASS: &str = "svelte-";
/// The same for what is after `data-`.
const DATA: [&str; 17] = [
    "callout-fold",
    "footnote-id",
    "footref",
    "heading",
    "highlight",
    "href",
    "task",
    "tooltip-position",
    // `NoteViewer.svelte`: which note a link opens, and whether a callout is folded.
    "fold",
    "path",
    "target",
    // `safe-html.ts`: which task a checkbox is.
    "toggle-task",
    // `ChatMessage.svelte`.
    "note-target",
    // `app.css` and the themes: other colours for all that is in it, and no transitions.
    "mode",
    "theme",
    "theme-switching",
    "tone",
];
/// And how no name after `data-` can start. By these the viewer finds the parts and the tasks, see
/// [`write_parts`](crate::html::write_parts).
const DATA_START: &str = "ns-";
/// And how an `id` or a `name` cannot start. The first two are of footnotes. A browser makes each `id` a property of `window`, if that has
/// none with the name. There the app looks for `__TAURI__` and `notesmithCaptures`, and CodeMirror for `requestIdleCallback`. All others that Obsidian
/// takes out stay, by difference 22 of `docs/obsidian-differences.md`.
const IDS: [&str; 5] = [
    "fn-",
    "fnref-",
    "__",
    "notesmithCaptures",
    "requestIdleCallback",
];

/// Of an `input`. Not `file`, `image` and `password`: these become a field for text.
const INPUTS: [&str; 19] = [
    "button",
    "checkbox",
    "color",
    "date",
    "datetime-local",
    "email",
    "hidden",
    "month",
    "number",
    "radio",
    "range",
    "reset",
    "search",
    "submit",
    "tel",
    "text",
    "time",
    "url",
    "week",
];

/// What a value has to be.
#[derive(Clone, Copy)]
enum Value {
    /// Anything, because it does nothing.
    Any,
    /// Where a link leads. As in Markdown, anything but a program: what a click opens is for the app to say, which has a list.
    Link,
    Media,
    /// The same, but Obsidian has no `data:` there.
    Poster,
    /// Several of them, with sizes.
    MediaSet,
    /// For which windows it is.
    Query,
    /// An address that nothing opens, or what Obsidian takes for one.
    NoProgram,
    /// None of [`ROLES`]. There can be several.
    Role,
    Style,
    Class,
    /// An `id` or a `name`.
    Name,
    OneOf(&'static [&'static str]),
}

/// Attributes that any element can have with any value, as in Obsidian, by captures that are not in the corpus yet. They say how something looks
/// or what it is, and do nothing on an element that they are not for.
///
/// **Not there, though Obsidian keeps them:** `action`, `enctype`, `method` and `novalidate` send something, `allow`, `allowfullscreen` and `sandbox` are
/// for frames, `autoplay` starts a sound, `background` loads, `command`, `commandfor`, `popovertarget` and `popovertargetaction` act on another element by its `id`,
/// `ismap` and `usemap` change where a link leads, `nonce` is for programs, the `for` of a `label` presses what has that `id`, also in the app, a `pattern` can take a browser very long, and `rel` is the writer's.
const ANYWHERE: [&str; 87] = [
    "accept",
    "align",
    "alt",
    "autocapitalize",
    "autocomplete",
    "bgcolor",
    "border",
    "capture",
    "cellpadding",
    "cellspacing",
    "checked",
    "clear",
    "color",
    "cols",
    "colspan",
    "controls",
    "controlslist",
    "coords",
    "crossorigin",
    "datetime",
    "decoding",
    "default",
    "direction",
    "disabled",
    "disablepictureinpicture",
    "disableremoteplayback",
    "download",
    "draggable",
    "enterkeyhint",
    "exportparts",
    "face",
    "frame",
    "frameborder",
    "headers",
    "height",
    "hidden",
    "high",
    "hreflang",
    "inert",
    "inputmode",
    "integrity",
    "kind",
    "label",
    "lang",
    "list",
    "loop",
    "low",
    "max",
    "maxlength",
    "min",
    "minlength",
    "multiple",
    "muted",
    "noshade",
    "nowrap",
    "open",
    "optimum",
    "part",
    "placeholder",
    "playsinline",
    "popover",
    "preload",
    "readonly",
    "required",
    "rev",
    "reversed",
    "rows",
    "rowspan",
    "scope",
    "selected",
    "shape",
    "sizes",
    "slot",
    "span",
    "spellcheck",
    "srclang",
    "start",
    "step",
    "summary",
    "title",
    "translate",
    "valign",
    "value",
    "version",
    "width",
    "wrap",
    "xmlns",
];

/// The names after `aria-`, for each element too. **Not there:** `live` reads something out at once, `modal` hides all of the app from a screen
/// reader, and `owns` moves another element.
const ARIA: [&str; 48] = [
    "activedescendant",
    "atomic",
    "autocomplete",
    "braillelabel",
    "brailleroledescription",
    "busy",
    "checked",
    "colcount",
    "colindex",
    "colindextext",
    "colspan",
    "controls",
    "current",
    "describedby",
    "description",
    "details",
    "disabled",
    "errormessage",
    "expanded",
    "flowto",
    "haspopup",
    "hidden",
    "invalid",
    "keyshortcuts",
    "label",
    "labelledby",
    "level",
    "multiline",
    "multiselectable",
    "orientation",
    "placeholder",
    "posinset",
    "pressed",
    "readonly",
    "relevant",
    "required",
    "roledescription",
    "rowcount",
    "rowindex",
    "rowindextext",
    "rowspan",
    "selected",
    "setsize",
    "sort",
    "valuemax",
    "valuemin",
    "valuenow",
    "valuetext",
];

/// The roles that are not allowed. The first of them are read out at once, and with the others a screen reader takes the note for a window
/// of the app or leaves it the keyboard.
const ROLES: [&str; 8] = [
    "alert",
    "log",
    "marquee",
    "status",
    "timer",
    "alertdialog",
    "dialog",
    "application",
];

/// **The list of attributes that are allowed**, with [`ANYWHERE`] and [`ARIA`].
fn allowed(element: &str, name: &str) -> Option<Value> {
    if let Some(name) = name.strip_prefix("aria-") {
        return ARIA.contains(&name).then_some(Value::Any);
    }
    Some(match name {
        "class" => Value::Class,
        "id" => Value::Name,
        "style" => Value::Style,
        "dir" => Value::OneOf(&["ltr", "rtl", "auto"]),
        "role" => Value::Role,
        // Others would come before all of the app when somebody goes on with Tab.
        "tabindex" => Value::OneOf(&["0", "-1"]),
        "media" => Value::Query,
        "cite" | "size" => Value::NoProgram,
        // With one, an image is a property of `document`, instead of what a browser has there.
        "name" if element != "img" => Value::Name,
        "href" if element == "a" => Value::Link,
        "poster" if element == "video" => Value::Poster,
        "src" if matches!(element, "img" | "audio" | "video" | "source") => Value::Media,
        "srcset" if matches!(element, "img" | "source") => Value::MediaSet,
        "type" if element == "input" => Value::OneOf(&INPUTS),
        "type" => Value::Any,
        _ if ANYWHERE.contains(&name) => Value::Any,
        _ => return None,
    })
}

/// Whether the scheme of an address is in the list, or it has none. A browser drops white space and control
/// characters before it, and tabs and line endings wherever they are.
fn is_allowed(address: &str, schemes: &[&str]) -> bool {
    let address = address.trim_start_matches(|it| it <= ' ');
    let characters = address
        .chars()
        .filter(|it| !matches!(it, '\t' | '\n' | '\r'));
    let is_part = |it: &char| it.is_ascii_alphanumeric() || matches!(it, '+' | '-' | '.');
    let has_scheme = address.starts_with(|it: char| it.is_ascii_alphabetic())
        && characters.clone().find(|it| !is_part(it)) == Some(':');
    !has_scheme
        || schemes.iter().any(|scheme| {
            let start = characters.clone().take(scheme.len() + 1);
            let start = start.map(|it| it.to_ascii_lowercase());
            start.eq(scheme.chars().chain([':']))
        })
}

/// Obsidian keeps `data:` there, but only if it is written like this, by captures that are not in the corpus yet.
fn is_program_as_media(address: &str) -> bool {
    is_program(without_blanks(address)) && !address.starts_with("data:")
}

pub(crate) fn is_space(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\u{c}' | '\r' | ' ')
}

/// The elements that go with all that is in them. For a browser the content of the first ones is text up to the end
/// tag, and there are no others in it.
const GONE: [(&str, bool); 10] = [
    ("script", false),
    ("style", false),
    ("xmp", false),
    ("iframe", false),
    ("noembed", false),
    ("noframes", false),
    ("noscript", true),
    ("template", true),
    ("svg", true),
    ("math", true),
];

/// What a browser puts before the body, if nothing else is before it.
const OF_HEAD: [&str; 11] = [
    "base", "basefont", "bgsound", "head", "html", "link", "meta", "noframes", "noscript",
    "script", "style",
];

/// Those that are not on the page and never have anything in them in a table.
const EMPTY: [&str; 9] = [
    "body", "embed", "form", "frame", "frameset", "keygen", "param", "source", "track",
];

/// Nor these. Nothing starts again before them, as they are blocks or parts of `ruby`.
const NOT_IN_TEXT: [&str; 4] = ["listing", "rb", "rtc", "search"];

/// A tag of the note.
struct Tag {
    name: Range<usize>,
    is_end: bool,
    /// It ends with `/>`, which counts in SVG and MathML only.
    is_closed: bool,
    /// After its `>`.
    end: usize,
}

/// The names of attributes, and their values if they have one.
#[derive(Default)]
struct Attributes(Vec<(Range<usize>, Range<usize>)>);

impl Attributes {
    /// As it stands. The first counts if there are several.
    fn find<'p>(&self, page: &'p str, name: &str) -> Option<&'p str> {
        let mut all = self.0.iter();
        let found = all.find(|(it, _)| {
            page.get(it.clone())
                .is_some_and(|it| it.eq_ignore_ascii_case(name))
        });
        page.get(found?.1.clone())
    }
}

/// The page that a browser would make of this one, without what is not allowed. `notes` says where it has HTML of the
/// note. All else is of the writer: its tags are whole, and in its text and its values `<` and `>` are escaped.
///
/// Also gives how much text is between the place of the reader and the text that is looked for, see [`Page::before`](crate::html::Page::before).
pub(crate) fn clean(
    page: &str,
    notes: &[(u32, u32)],
    most: usize,
    reader: Reader,
    file: FindFile,
) -> Result<(String, Option<usize>), Refusal> {
    let mut cleaner = Cleaner::new(page, notes, most, file);
    cleaner.mark = reader.place;
    cleaner.marks = reader.marks;
    let hit = reader.hit.and_then(|at| page.get(at..));
    cleaner.hit = hit.map(|rest| rest.as_ptr() as usize);
    let (cleaned, all, most) = cleaner.clean()?;
    let (moved, is_held) = moved::before_tables(cleaned, most)?;
    let mut page = with_directions_by_parents(with_what_is_inside(moved, most, all)?)?;
    let marked = reader.place.and_then(|_| page.find(MARKED));
    if let Some(marked) = marked {
        page.replace_range(marked..marked + MARKED.len(), "");
    }
    let Some(found) = hit.and_then(|_| page.find(HIT)) else {
        return Ok((page, None));
    };
    page.remove(found);
    let before = length_shown(&page, marked.unwrap_or(0), found);
    // What is held is not where the browser has it.
    Ok((page, before.filter(|_| !is_held)))
}

/// Before the text that is looked for, until the page is done. No page has this, as a browser drops it.
const HIT: char = '\0';

/// At the end of the value of [`Reader::place`], until then too. The text of a note can look like that attribute, but it never has this.
const MARKED: &str = "\0\0";

/// What the page is to say about a place in it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Reader<'m> {
    /// An attribute for a tag of the writer, and where in that it belongs. If HTML of the note is there, an empty `span` before it has
    /// the attribute.
    pub(crate) place: Option<(usize, &'m str)>,
    /// Where a text of the page is that somebody looks for.
    pub(crate) hit: Option<usize>,
    /// Attributes for tags of the writer. The page does not have them, so whatever a note has open there, they cannot get into it.
    pub(crate) marks: &'m [Mark],
}

/// An attribute by which the app finds a heading, the box of a task or the place of an embedded note, see
/// [`write_parts`](crate::html::write_parts). It is the same as in the tag of the writer, but for the note it is not there: it gets on the page
/// only with that tag.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    /// Where it belongs on the page.
    pub(crate) at: u32,
    pub(crate) name: &'static str,
    pub(crate) key: u64,
    pub(crate) number: u32,
}

impl Mark {
    pub(crate) fn each_piece(&self, push: &mut dyn FnMut(&str)) {
        push(" data-ns-");
        push(self.name);
        push("=\"");
        push(Number::hexadecimal(self.key).text().trim_start_matches('-'));
        push(" ");
        push(Number::decimal(self.number).text());
        push("\"");
    }

    pub(crate) fn len(&self) -> usize {
        let mut length = 0;
        self.each_piece(&mut |piece| length += piece.len());
        length
    }
}

/// Whether a browser has nothing on the page yet after this start of one, such as only a comment or a `<style>` and white space.
pub(crate) fn leaves_nothing(
    page: &str,
    notes: &[(u32, u32)],
    most: usize,
) -> Result<bool, Refusal> {
    let mut cleaner = Cleaner::new(page, notes, most, &|_| Ok(None));
    cleaner.read();
    match cleaner.html.refusal.or(cleaner.open.refusal) {
        Some(refusal) => Err(refusal),
        // White space at the start stays, see [`Cleaner::clean`].
        None => Ok(cleaner.is_in_head && !page.starts_with(is_space)),
    }
}

/// Where the empty `span` with the mark of [`clean`] is in this, if it has one. The rest of the page is the same as without it.
/// [`with_what_is_inside`] need not know it: within an element there is always a line ending before it, which counts as something too.
fn mark_in(page: &str) -> Option<Range<usize>> {
    let at = page.find(MARKED)?;
    let start = page.get(..at)?.rfind('<')?;
    let end = "\0\0\"></span>";
    let is_it = page.get(start..)?.starts_with("<span ") && page.get(at..)?.starts_with(end);
    is_it.then_some(start..at + end.len())
}

/// How the class of a language starts.
const LANGUAGE: &str = "language-";

/// The class of code that has its colours.
const IS_LOADED: &str = "is-loaded";

/// One that only the writer can give. `Tag` is another one, as all that reads them is exact: a style of the app in a page with a doctype,
/// and its code.
fn is_own_class(name: &str) -> bool {
    name.starts_with(CLASS) || CLASSES.contains(&name)
}

/// Where the value of this attribute is in a tag that the cleaner wrote: a space is before each name, and each value is in double
/// quotes, with none in it. One after the other, because a value can end with ` dir=` too.
fn value_of(tag: &str, name: &str) -> Option<(usize, usize)> {
    let mut at = tag.find(' ')?;
    loop {
        let rest = tag.get(at..)?.strip_prefix(' ')?;
        at += 1;
        let length = rest.find([' ', '='])?;
        let is_it = rest.get(..length)? == name;
        at += length;
        let Some(value) = tag.get(at..)?.strip_prefix("=\"") else {
            continue;
        };
        let from = at + "=\"".len();
        let to = from + value.find('"')?;
        if is_it {
            return Some((from, to));
        }
        at = to + 1;
    }
}

/// Where the value of `class` in this tag is.
fn classes(tag: &str) -> Option<(usize, usize)> {
    value_of(tag, "class")
}

/// The language of a `code` that has colours, as the cleaner and the writer write it.
fn language(tag: &str) -> Option<&str> {
    let (from, to) = classes(tag)?;
    let names = tag.get(from..to)?.strip_suffix(" is-loaded")?;
    names
        .split(' ')
        .next_back()
        .filter(|it| it.starts_with(LANGUAGE))
}

/// What is between the tags there. For Obsidian an embed is only a link then, so it has the text of that.
fn texts<'p>(
    page: &'p str,
    (start, end): (usize, usize),
    embeds: &'p [(usize, usize)],
) -> impl Iterator<Item = &'p str> {
    let first = embeds.partition_point(|it| it.0 < start);
    let mut embeds = embeds.get(first..).unwrap_or_default().iter();
    let mut at = start;
    let parts = std::iter::from_fn(move || {
        let (from, embed) = (at, embeds.next().filter(|it| it.0 < end));
        if from >= end {
            return None;
        }
        at = embed.map_or(end, |it| it.1);
        let own = page.get(from..embed.map_or(end, |it| it.0));
        let tag = embed.and_then(|it| page.get(it.0..it.1)?.split('>').next());
        Some((own.unwrap_or_default(), tag.and_then(text_of_embed)))
    });
    let texts = parts.flat_map(|(own, embed)| {
        // The first one has no tag before it.
        let own = own
            .split('<')
            .enumerate()
            .map(|(index, piece)| match index {
                0 => piece,
                _ => piece.split_once('>').map_or("", |(_, text)| text),
            });
        let (text, size) = embed.unwrap_or_default();
        let (width, height) = size.unwrap_or_default();
        let between = if text.is_empty() || width.is_empty() {
            ""
        } else {
            "|"
        };
        let times = if height.is_empty() { "" } else { "x" };
        own.chain([text, between, width, times, height])
    });
    texts.filter(|text| !text.is_empty())
}

/// Whether colours leave something else of it.
fn is_changed_by_colours(page: &str, content: (usize, usize), embeds: &[(usize, usize)]) -> bool {
    let text = page.get(content.0..content.1).unwrap_or_default();
    let mark = mark_in(text).unwrap_or(0..0);
    let before = text.get(..mark.start).unwrap_or_default();
    let rest = text.get(mark.end..).unwrap_or_default();
    // An entity can be a U+00A0.
    let is_it = |text: &str| text.contains(['<', '&', '\u{a0}']);
    (is_it(before) || is_it(rest)) && texts(page, content, embeds).next().is_some()
}

/// The tag of a `pre` with the language of the code in it instead of its own one.
fn with_language(tag: &str, language: &str, html: &mut Html) {
    let Some((from, to)) = classes(tag) else {
        html.push(tag);
        html.push(" class=\"");
        html.push(language);
        html.push("\"");
        return;
    };
    html.push(tag.get(..from).unwrap_or_default());
    let names = tag.get(from..to).unwrap_or_default().split(is_space);
    for name in names.filter(|it| !it.is_empty() && !it.starts_with(LANGUAGE)) {
        html.push(name);
        html.push(" ");
    }
    html.push(language);
    html.push(tag.get(to..).unwrap_or_default());
}

/// An element that is open in [`with_what_is_inside`].
struct Around {
    element: &'static Element,
    /// Where its start tag is on the page, without its `>`.
    tag: (usize, usize),
    /// It has a table, and nothing else so far.
    has_table: bool,
    has_others: bool,
    /// How many cells start before it.
    cells: usize,
    /// For a `pre`, whether code is directly in it.
    has_code: bool,
    /// For a `pre`, the tag of the last code in it that has a language.
    language: Option<(usize, usize)>,
    /// For a `code`, whether it has a language.
    is_coloured: bool,
    embed: Option<InEmbed>,
}

/// An embed that is open in [`with_what_is_inside`]: what was there before it.
struct InEmbed {
    in_embed: usize,
    ends: usize,
    changes: usize,
    copies: usize,
}

struct Cell {
    tag: (usize, usize),
    is_from_right: Option<bool>,
    /// The writer has given it a direction, and not the note.
    has_direction: bool,
    /// For how many lone tables, or elements with one, it is the first one.
    lone: usize,
}

/// What a start tag gets, or a place without a tag.
struct Change {
    tag: (usize, usize),
    /// It is around a lone table, and not only a cell of one.
    is_around: bool,
    what: New,
}

enum New {
    /// Beside a lone table. None if the table has no cells.
    Direction(Option<&'static str>),
    /// For a cell of the writer.
    NoDirection,
    /// For a `pre`, see [`Around::language`].
    Language((usize, usize)),
    /// At the end of a `pre`.
    CopyButton,
    /// Without the tags in it, for a `code` with a language.
    Text,
}

impl Change {
    /// The tag as it will be, without its `>`. The direction stays the last thing in it, as [`with_directions_by_parents`] needs it.
    fn write(&self, tag: &str, direction: Option<&'static str>, html: &mut Html) {
        let name = tag.trim_start_matches('<').split(' ').next();
        let is_by_parent = name.is_some_and(has_direction_by_parent);
        let written = |it: &str| tag.strip_suffix(it).map(|before| (before, it.len()));
        let own = || {
            let all = [
                " dir=\"ltr\"",
                " dir=\"rtl\"",
                " dir=\"ltr\" ",
                " dir=\"rtl\" ",
                OWN_AUTO,
            ];
            all.into_iter().find_map(written)
        };
        let fixed = written(KEPT_DIRECTION).or_else(|| written(DIRECTION));
        let (before, length) = fixed.or_else(own).unwrap_or((tag, 0));
        let last = tag.get(tag.len() - length..).unwrap_or_default();
        if self.is_around {
            scroll(before, html);
        } else {
            html.push(before);
        }
        // Then `auto` is not that of the note, see [`Cleaner::push_start`].
        let is_of_obsidian = || {
            let names = classes(tag).and_then(|(from, to)| tag.get(from..to));
            let is_callout = names.is_some_and(|it| it.split(is_space).any(|it| it == "callout"));
            is_callout || name.is_some_and(has_direction)
        };
        let is_fixed = last == DIRECTION && !is_by_parent && is_of_obsidian();
        let is_replaced = last != KEPT_DIRECTION && !is_fixed;
        match direction.filter(|_| is_replaced) {
            Some("auto") if is_by_parent => html.push(KEPT_DIRECTION),
            Some(direction) => {
                html.push_attribute("dir", direction);
                html.push(if is_by_parent { " " } else { "" });
            }
            None => html.push(last),
        }
    }
}

const SCROLLS: &str = r#" style="overflow-x: auto;""#;

/// A tag with this style too, behind those that it has.
fn scroll(tag: &str, html: &mut Html) {
    let style = value_of(tag, "style");
    let Some((before, after)) = style.and_then(|(_, end)| tag.split_at_checked(end)) else {
        html.push(tag);
        html.push(SCROLLS);
        return;
    };
    html.push(before);
    html.push(
        match before.trim_end_matches(is_space).chars().next_back() {
            Some('"') => "",
            Some(';') => " ",
            _ => "; ",
        },
    );
    html.push("overflow-x: auto;");
    html.push(after);
}

/// What goes into an element. What a table still has outside of its cells, a browser puts before it.
fn add_child(open: &mut [Around], child: Option<&Element>, is_blank: bool) {
    let is_table = child.is_some_and(|it| it.name == "table");
    let is_part = child.is_some_and(Element::is_part) && !is_table;
    for around in open.iter_mut().rev() {
        let element = around.element;
        if element.is_part() && !element.is_cell() && element.name != "caption" {
            if is_blank || is_part {
                return;
            }
            continue;
        }
        if is_table && !around.has_table {
            around.has_table = true;
        } else {
            around.has_others = true;
        }
        return;
    }
}

/// By the first letter of a text of the page, which can be a character reference of the note.
fn direction_of(text: &str) -> Result<Option<bool>, Refusal> {
    let text = decoded(text, Rules::Text)?;
    Ok(text.chars().find_map(is_letter_from_right))
}

/// All cells that wait for a letter, up to the embed that this is in, have one now.
fn letter(
    is_from_right: Option<bool>,
    in_embed: usize,
    waiting: &mut Vec<usize>,
    cells: &mut [Cell],
) {
    if is_from_right.is_none() {
        return;
    }
    for cell in waiting.drain(in_embed.min(waiting.len())..) {
        if let Some(cell) = cells.get_mut(cell) {
            cell.is_from_right = is_from_right;
        }
    }
}

/// How the writer starts a formula in a line. No note can have this class.
const MATHS: &str = r#"<span class="math math-inline is-loaded">"#;
const MATHS_BLOCK: &str = r#"<span class="math math-block is-loaded">"#;

fn name_of_direction(is_from_right: Option<bool>) -> &'static str {
    match is_from_right {
        Some(true) => "rtl",
        Some(false) => "ltr",
        None => "auto",
    }
}

/// Obsidian makes an element scroll that has a table and nothing else, not even white space, and gives it and all cells in it a direction, by
/// captures that are not in the corpus yet. If the page itself is a lone table, which `all` says, only its cells have directions, by
/// `raw-html/boundary-table` and `html-blocks/f4b69d8dac`. Then all cells of tables in them have one too, whatever is beside those, and
/// so it is if the page is a table of Markdown. A table that is all of its paragraph is not in there on our page, but its cells have them.
///
/// A `pre` gets the language of the `code` that is directly in it, and the button that copies it, by captures too.
///
/// Of a `code` with a language only the text stays, because Obsidian colours that and puts it there instead. Without any text nothing is
/// coloured, so all stays. A U+00A0 is a space then. By captures too.
///
/// As [`with_directions_by_parents`], this reads the tags that the cleaner wrote. It adds nothing but `dir`, one fixed style, the class
/// of a language, which the cleaner wrote too, and the writer's button.
fn with_what_is_inside(page: String, most: usize, all: All) -> Result<String, Refusal> {
    if !page.contains("<table") && !page.contains("<pre") && !page.contains("<code") {
        return Ok(page);
    }
    let mut open: Vec<Around> = Vec::new();
    let mut cells: Vec<Cell> = Vec::new();
    // The open cells that have no letter yet.
    let mut waiting: Vec<usize> = Vec::new();
    let mut changes: Vec<Change> = Vec::new();
    // The embeds in code with a language, in order and none in another one: from the start tag to behind the end.
    let mut embeds: Vec<(usize, usize)> = Vec::new();
    // Which of these is the first that is in the same embed as this place.
    let mut in_embed = 0;
    // How many are open, also of the code with a language.
    let (mut buttons, mut codes) = (0, 0);
    // How long the buttons are that this adds.
    let mut copies = 0;
    // For each element with a lone table, which cell is the first behind it. Never less than for the one before.
    let mut ends: Vec<usize> = Vec::new();
    let mut at = 0;
    while let Some(length) = page.get(at..).and_then(|rest| rest.find('<')) {
        let start = at + length;
        let text = page.get(at..start).unwrap_or_default();
        if waiting.len() > in_embed {
            letter(direction_of(text)?, in_embed, &mut waiting, &mut cells);
        }
        if !text.is_empty() {
            add_child(&mut open, None, text.chars().all(is_space));
        }
        let rest = page.get(start..).unwrap_or_default();
        if rest.starts_with("<svg") {
            add_child(&mut open, None, false);
            at = rest
                .find("</svg>")
                .map_or(page.len(), |it| start + it + "</svg>".len());
            continue;
        }
        let Some(length) = rest.find('>') else {
            break;
        };
        at = start + length + 1;
        let is_end = rest.starts_with("</");
        let name = rest
            .get(1 + usize::from(is_end)..length)
            .unwrap_or_default();
        let name = name.split([' ', '\t']).next().unwrap_or_default();
        let Some(element) = Element::find(name) else {
            continue;
        };
        // An item or a paragraph can end with a space too, which says something else there.
        let own_cell = rest
            .get(..length)
            .filter(|_| element.is_cell())
            .and_then(|it| it.strip_suffix(OWN_CELL));
        let tag = (start, start + own_cell.map_or(length, str::len));
        if is_end {
            let Some(last) = open.pop() else {
                continue;
            };
            if last.element.is_cell() && waiting.last().is_some_and(|it| *it + 1 == last.cells) {
                waiting.pop();
            }
            if let Some(embed) = last.embed {
                // It was read alone before. What is around it says nothing of its cells.
                in_embed = embed.in_embed;
                cells.truncate(last.cells);
                ends.truncate(embed.ends);
                changes.truncate(embed.changes);
                copies = embed.copies;
                if codes > 0
                    && page
                        .get(last.tag.0 + 1..last.tag.1)
                        .is_some_and(|it| self::embed(it).is_some())
                {
                    // None is in another one: an embedded note is a part of its own.
                    embeds.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                    embeds.push((last.tag.0, at));
                }
            }
            buttons -= usize::from(last.element.name == "button");
            if last.is_coloured {
                codes -= 1;
                let content = (last.tag.1 + 1, start);
                if codes == 0 && is_changed_by_colours(&page, content, &embeds) {
                    changes.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                    changes.push(Change {
                        tag: content,
                        is_around: true,
                        what: New::Text,
                    });
                }
            }
            // That of the writer is there already. No button can be in another one.
            let before = page.get(..start).unwrap_or_default();
            let has_button = buttons > 0 || !last.has_code || before.ends_with(COPY_BUTTON);
            changes.try_reserve(3).map_err(|_| Refusal::OutOfMemory)?;
            if !has_button {
                // In a code with a language it can go again. All others stay, and this saves the time for the rest.
                copies += if codes == 0 { COPY_BUTTON.len() } else { 0 };
                if copies > most {
                    return Err(Refusal::TooMuchHtml);
                }
                changes.push(Change {
                    tag: (start, start),
                    is_around: false,
                    what: New::CopyButton,
                });
            }
            if let Some(code) = last.language {
                changes.push(Change {
                    tag: last.tag,
                    is_around: false,
                    what: New::Language(code),
                });
            }
            let is_around = last.has_table && !last.has_others;
            // Not the paragraph, because the table is not in there on our page.
            let is_lone = last.element.name == "table"
                && page.get(..last.tag.1).is_some_and(|it| it.ends_with(LONE));
            if is_around || is_lone {
                let first = cells.get_mut(last.cells);
                let direction = first.map(|cell| {
                    cell.lone += 1;
                    cell.is_from_right
                });
                if is_around {
                    changes.push(Change {
                        tag: last.tag,
                        is_around: true,
                        what: New::Direction(direction.map(name_of_direction)),
                    });
                }
                if direction.is_some() {
                    ends.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
                    ends.push(cells.len());
                }
            }
            continue;
        }
        add_child(&mut open, Some(element), false);
        if element.is_void() {
            continue;
        }
        let has_language =
            element.name == "code" && language(rest.get(..length).unwrap_or_default()).is_some();
        codes += usize::from(has_language);
        buttons += usize::from(element.name == "button");
        if element.name == "code" {
            if let Some(pre) = open.last_mut().filter(|it| it.element.name == "pre") {
                pre.has_code = true;
                if has_language {
                    pre.language = Some(tag);
                }
            }
        }
        if element.is_cell() {
            cells.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            waiting.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            waiting.push(cells.len());
            let text = page.get(tag.0..tag.1).unwrap_or_default();
            cells.push(Cell {
                tag,
                is_from_right: None,
                has_direction: own_cell.is_none() && value_of(text, "dir").is_some(),
                lone: 0,
            });
        }
        let direction = rest.get(1..).and_then(embed);
        let embed = direction.map(|direction| {
            letter(direction, in_embed, &mut waiting, &mut cells);
            let embed = InEmbed {
                in_embed,
                ends: ends.len(),
                changes: changes.len(),
                copies,
            };
            in_embed = waiting.len();
            embed
        });
        if matches!(rest.get(..=length), Some(MATHS | MATHS_BLOCK)) {
            // In a formula there is only text, of which the letters count that are drawn.
            let latex = page.get(at..).unwrap_or_default();
            let latex = latex.split('<').next().unwrap_or_default();
            let direction = maths::direction(latex, is_letter_from_right);
            letter(direction, in_embed, &mut waiting, &mut cells);
            at += latex.len();
        }
        open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        open.push(Around {
            element,
            tag,
            has_table: false,
            has_others: false,
            cells: cells.len(),
            has_code: false,
            language: None,
            is_coloured: has_language,
            embed,
        });
    }
    // A table that the writer took for a lone one is none if HTML in a cell ends it or puts something before it. What the note says of a
    // cell stays.
    let is_no_table = all == All::OwnTableAndOthers;
    let is_table = match all {
        All::Table => true,
        // Its cells have no direction if the writer has seen something else.
        All::OwnTable => cells.first().is_some_and(|it| it.has_direction),
        All::OwnTableAndOthers | All::Other => false,
    };
    let mut lone = usize::from(is_table);
    let mut ends = ends.into_iter().peekable();
    for (index, cell) in cells.iter().enumerate() {
        while ends.next_if(|end| *end <= index).is_some() {
            lone -= 1;
        }
        lone += cell.lone;
        if is_no_table && lone == 0 && cell.has_direction {
            changes.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            changes.push(Change {
                tag: cell.tag,
                is_around: false,
                what: New::NoDirection,
            });
        }
        if lone > 0 {
            changes.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            changes.push(Change {
                tag: cell.tag,
                is_around: false,
                what: New::Direction(Some(name_of_direction(cell.is_from_right))),
            });
        }
    }
    if changes.is_empty() {
        return Ok(page);
    }
    // A cell can be around a lone table too. That says all then: the direction is that of the first cell in
    // there, also if there is a letter only in the cells behind it, by captures too.
    changes.sort_unstable_by_key(|it| (it.tag.0, !it.is_around));
    changes.dedup_by_key(|it| it.tag.0);
    let mut html = Html::new(page.len(), most);
    let mut from = 0;
    for change in &changes {
        let (start, end) = change.tag;
        // In a code of which only the text stays.
        if start < from {
            continue;
        }
        html.push(page.get(from..start).unwrap_or_default());
        let tag = page.get(start..end).unwrap_or_default();
        match change.what {
            New::Direction(direction) => change.write(tag, direction, &mut html),
            New::NoDirection => {
                // The writer writes it last.
                let (before, _) = tag.rsplit_once(" dir=").unwrap_or((tag, ""));
                html.push(before);
            }
            New::CopyButton => html.push(COPY_BUTTON),
            New::Language((from, to)) => {
                let language = page.get(from..to).and_then(language).unwrap_or_default();
                with_language(tag, language, &mut html);
            }
            New::Text => {
                // The colours are HTML that is read again, so a carriage return is a line feed, and with one behind it a single one.
                let mut is_after_return = false;
                for text in texts(&page, change.tag, &embeds) {
                    for (index, part) in decoded(text, Rules::Text)?.split('\r').enumerate() {
                        if index > 0 {
                            html.push("\n");
                            is_after_return = true;
                        }
                        let rest = part.strip_prefix('\n').filter(|_| is_after_return);
                        is_after_return &= part.is_empty();
                        for (index, part) in rest.unwrap_or(part).split(HIT).enumerate() {
                            if index > 0 {
                                html.push(HIT.encode_utf8(&mut [0; 4]));
                            }
                            html.push_coloured(part);
                        }
                    }
                }
            }
        }
        from = end;
    }
    html.push(page.get(from..).unwrap_or_default());
    html.finish()
}

/// A `p` and an `li` have `dir="auto"`, but if the element right around them has a `dir`, they have only that of the note, by captures
/// that are not in the corpus yet. What is around them is only known at the end, because a browser moves some. So the cleaner
/// writes one for each, see [`Cleaner::push_direction_by_parent`], and here it goes again. In place, because a page can be long.
///
/// This changes nothing but a `dir` and the space behind it. The tags are those that the cleaner wrote: each end tag belongs to
/// the innermost element, and in texts and values `<`, `>` and `"` are escaped.
fn with_directions_by_parents(page: String) -> Result<String, Refusal> {
    let mut page = page.into_bytes();
    // Of each that is open, whether it has one.
    let mut open: Vec<bool> = Vec::new();
    let (mut from, mut to, mut at) = (0, 0, 0);
    while let Some(length) = find(&page, at, b"<") {
        let start = at + length;
        let Some(length) = find(&page, start, b">") else {
            break;
        };
        at = start + length + 1;
        let tag = page.get(start + 1..at - 1).unwrap_or_default();
        if tag.starts_with(b"svg") {
            at = find(&page, start, b"</svg>").map_or(page.len(), |it| start + it);
            continue;
        }
        if matches!(tag, b"" | b"/" | b"!") {
            // For [`moved`].
            move_back(&mut page, from..start, to);
            to += start - from;
            from = at;
            continue;
        }
        let is_end = tag.starts_with(b"/");
        let name = tag.get(usize::from(is_end)..).unwrap_or_default();
        let name = name
            .split(|it| matches!(it, b' ' | b'\t'))
            .next()
            .unwrap_or_default();
        let name = std::str::from_utf8(name).unwrap_or_default();
        let Some(element) = Element::find(name).filter(|it| !it.is_void()) else {
            continue;
        };
        if is_end {
            open.pop();
            continue;
        }
        let is_in_one = open.last().copied().unwrap_or_default();
        let text = std::str::from_utf8(tag).unwrap_or_default();
        let mut has_one = value_of(text, "dir").is_some();
        let mark = if element.is_cell() && text.ends_with(OWN_CELL) {
            Some(at - 1 - OWN_CELL.len())
        } else if element.name == "table" && (text.ends_with(FIRST) || text.ends_with(LONE)) {
            Some(at - 1 - LONE.len())
        } else {
            embed(text).map(|_| start + "<span ".len())
        };
        if has_direction_by_parent(element.name) {
            let end = at - 1;
            let edit = if tag.ends_with(DIRECTION.as_bytes()) {
                has_one = !is_in_one;
                is_in_one.then_some((end - DIRECTION.len(), ""))
            } else if tag.ends_with(OWN_AUTO.as_bytes()) {
                Some((end - 1, ""))
            } else if !tag.ends_with(b" ") {
                None
            } else if is_in_one || tag.ends_with(KEPT_DIRECTION.as_bytes()) {
                Some((end - 1, ""))
            } else {
                Some((end - OWN_LENGTH, DIRECTION))
            };
            if let Some((start, instead)) = edit {
                move_back(&mut page, from..start, to);
                to += start - from;
                if let Some(place) = page.get_mut(to..to + instead.len()) {
                    place.copy_from_slice(instead.as_bytes());
                }
                to += instead.len();
                from = end;
            }
        }
        if let Some(mark) = mark {
            move_back(&mut page, from..mark, to);
            to += mark - from;
            from = mark + LONE.len();
        }
        // What does not belong into a table, a browser moves before it. So that is in what is around the table.
        if matches!(element.name, "table" | "tbody" | "thead" | "tfoot" | "tr") {
            has_one = is_in_one;
        }
        open.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
        open.push(has_one);
    }
    let end = page.len();
    move_back(&mut page, from..end, to);
    page.truncate(to + end - from);
    // Whole characters are moved, so there is always one.
    Ok(String::from_utf8(page).unwrap_or_default())
}

/// How far behind `from` this is.
fn find(page: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    page.get(from..)?
        .windows(what.len())
        .position(|it| it == what)
}

/// Whether an address leads to a file of the vault, and from where a page loads that, if from anywhere.
pub(crate) type FindFile<'f> = &'f dyn Fn(&str) -> Result<Option<Option<String>>, Refusal>;

/// The page with these tags too, and how much of it is not counted, see [`Html::push_early`].
fn with_tags(
    page: &str,
    mut insertions: Vec<Insertion>,
    most: usize,
) -> Result<(String, usize), Refusal> {
    insertions.sort_unstable_by_key(|it| (it.at, it.order));
    let mut html = Html::new(page.len(), most);
    let mut from = 0;
    for insertion in &insertions {
        let at = insertion.at as usize;
        // Then it is shorter than it was.
        if let Some(refusal) = html.refusal {
            return Err(refusal);
        }
        html.push(page.get(from..at).unwrap_or_default());
        from = at;
        match insertion.tag {
            open::Tag::Start(element) => {
                html.push("<");
                html.push(element.name);
                html.push(">");
            }
            open::Tag::Copy(start, end) => {
                html.push(page.get(start as usize..end as usize).unwrap_or_default());
            }
            open::Tag::Early(element, 0, 0) => {
                html.push_early(element.name, element.name.len() + 2);
                html.push("<");
                html.push(element.name);
                html.push(">");
            }
            open::Tag::Early(element, start, end) => {
                html.push_early(element.name, (end - start) as usize);
                html.push(page.get(start as usize..end as usize).unwrap_or_default());
            }
            open::Tag::End(element) => {
                html.push("</");
                html.push(element.name);
                html.push(">");
            }
        }
    }
    html.push(page.get(from..).unwrap_or_default());
    let early = html.early;
    Ok((html.finish()?, early))
}

/// Right before a start tag that goes with its end tag if nothing is between them, see [`Cleaner::leave_out`].
pub(crate) const EARLY: &str = "<?>";

/// The page without these. In place, as in [`with_directions_by_parents`].
fn without_empty(page: String) -> Result<String, Refusal> {
    let mut page = page.into_bytes();
    // Where those tags start and end, as long as nothing is behind the last one. They are right behind one another.
    let mut empty: Vec<(usize, usize)> = Vec::new();
    let (mut from, mut to, mut at) = (0, 0, 0);
    while let Some(length) = find(&page, at, b"<") {
        let start = at + length;
        let Some(length) = find(&page, start, b">") else {
            break;
        };
        at = start + length + 1;
        let tag = page.get(start..at).unwrap_or_default();
        let (is_early, is_end) = (tag == EARLY.as_bytes(), tag.starts_with(b"</"));
        // Where this is when all before it is in its place.
        let place = to + start - from;
        if empty.last().is_some_and(|it| it.1 != place) {
            empty.clear();
        }
        if is_early {
            move_back(&mut page, from..start, to);
            (from, to) = (at, place);
            at += find(&page, at, b">").map_or(0, |it| it + 1);
            empty.try_reserve(1).map_err(|_| Refusal::OutOfMemory)?;
            empty.push((to, to + at - from));
        } else if let Some((first, _)) = empty.pop().filter(|_| is_end) {
            (from, to) = (at, first);
        }
    }
    let end = page.len();
    move_back(&mut page, from..end, to);
    page.truncate(to + end - from);
    // Whole tags go, so there is always one.
    Ok(String::from_utf8(page).unwrap_or_default())
}

struct Cleaner<'p> {
    /// Where the page has HTML of the note, in order.
    all_notes: &'p [(u32, u32)],
    page: &'p str,
    file: FindFile<'p>,
    /// Where the rest starts.
    at: usize,
    /// Elements of the writer that are open, from the first one in a `select` on, and whether they are on the page.
    in_select: Vec<(&'static Element, bool)>,
    /// See [`Reader::place`].
    mark: Option<(usize, &'p str)>,
    /// See [`Reader::marks`].
    marks: &'p [Mark],
    /// See [`Reader::hit`]. This is its address in memory.
    hit: Option<usize>,
    /// It is on the new page.
    is_found: bool,
    /// The next ones, or the one that this is in.
    notes: std::slice::Iter<'p, (u32, u32)>,
    note: Option<(u32, u32)>,
    html: Html,
    open: Elements,
    attributes: Attributes,
    /// Nothing so far that is in the body.
    is_in_head: bool,
    /// What the note says for the tag that is written now.
    own_direction: Option<&'static str>,
    /// How many tables of the note, how many of the writer, and how much else is in nothing.
    tables: usize,
    own_tables: usize,
    others: usize,
    /// Where the last text right in a table ends, and whether it is only white space: see [`Cleaner::is_blank_run`].
    run: (usize, bool),
    /// The name of an element of the note that is right in a table and does not go on the page, and how deep it is. A browser moves
    /// it before the table with all that is in it, white space too. Of others in it only those with the same name count: how many are open.
    gone: Option<(Range<usize>, usize, usize)>,
    /// Where the tags of all code with a language start that is on the page, in order.
    coloured: Vec<u32>,
    /// The tables that are in a paragraph for Obsidian and may be all that is in there, the innermost last.
    in_paragraph: Vec<InParagraph>,
}

/// Which places of a page are in a tag of the writer, asked from the front to the back. What the page has there nobody typed, but the author typed
/// the text between those tags. That goes by the signs alone: outside of the HTML of the note each `<` starts a tag of the writer and each
/// `>` ends one, as in its texts and values both are escaped, and no such tag goes on into the HTML of the note.
#[derive(Clone, Copy)]
struct OwnTags<'p> {
    page: &'p str,
    notes: &'p [(u32, u32)],
    at: usize,
    is_in: bool,
}

impl OwnTags<'_> {
    fn from(mut self, at: usize) -> Self {
        self.are_at(at);
        self
    }

    fn are_at(&mut self, at: usize) -> bool {
        let before = self
            .notes
            .partition_point(|(start, _)| *start as usize <= at);
        let last = before.checked_sub(1).and_then(|it| self.notes.get(it));
        let end = last.map_or(0, |(_, end)| *end as usize);
        if self.at < end {
            (self.at, self.is_in) = (end, false);
        }
        let signs = self.page.get(self.at..at).unwrap_or_default();
        if let Some(sign) = signs.rfind(['<', '>']) {
            self.is_in = signs.get(sign..).is_some_and(|it| it.starts_with('<'));
        }
        self.at = self.at.max(at);
        self.is_in
    }
}

/// A table that has ended its paragraph, and that was the first thing in there, or in an element in there. For Obsidian it is in it, so
/// its cells have directions if nothing comes behind it, by captures that are not in the corpus yet.
struct InParagraph {
    /// What it was in.
    element: &'static str,
    /// How deep the table is.
    depth: usize,
    /// Where the last character of its tag is on the page, which says it, see [`LONE`].
    mark: usize,
}

/// At the end of the tag of a table, until [`with_directions_by_parents`] takes it off: that it can be, and that it is all that its
/// paragraph has.
const FIRST: &str = " ";
const LONE: &str = "\t";

/// At the end of the tag of a cell for which the note says the direction, until then too. Those of the writer have none.
const OWN_CELL: &str = " ";

/// Behind the `<span ` of an embed, if the page will be cleaned: the direction of the text that a link in its place would show. For
/// the direction of a cell only that counts, and not what is in the embed. It goes with [`LONE`].
///
/// It says too whether there would be a link. One with an address would be a picture, which has no text.
pub(crate) fn mark_of_embed(is_link: bool, is_from_right: Option<bool>) -> &'static str {
    match is_from_right {
        _ if !is_link => NO_LINK,
        None => " ",
        Some(false) => "\t",
        Some(true) => "\n",
    }
}

const NO_LINK: &str = "\u{c}";

/// The text that a link in place of this embed would show, by its tag: that of its `alt`, and the size. If it has only a size, the `alt`
/// is the link.
fn text_of_embed(tag: &str) -> Option<(&str, Option<(&str, &str)>)> {
    let rest = tag.strip_prefix("<span ")?;
    if rest.starts_with(NO_LINK) {
        return None;
    }
    let value = |name| tag.get(value_of(tag, name).map(|(from, to)| from..to)?);
    let text = value("alt").unwrap_or_default();
    let Some(width) = value("width") else {
        return Some((text, None));
    };
    let is_only_size = value("src") == Some(text);
    let text = if is_only_size { "" } else { text };
    Some((text, Some((width, value("height").unwrap_or_default()))))
}

/// None if the tag is not that of an embed. No other tag of the page has two spaces.
fn embed(tag: &str) -> Option<Option<bool>> {
    match tag.strip_prefix("span ")?.chars().next()? {
        ' ' | '\u{c}' => Some(None),
        '\t' => Some(Some(false)),
        '\n' => Some(Some(true)),
        _ => None,
    }
}

/// What all of the page is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum All {
    /// A single table of the note.
    Table,
    /// One of the writer.
    OwnTable,
    /// The same, and something beside it.
    OwnTableAndOthers,
    Other,
}

impl<'p> Cleaner<'p> {
    fn new(page: &'p str, notes: &'p [(u32, u32)], most: usize, file: FindFile<'p>) -> Self {
        let all_notes = notes;
        let mut notes = notes.iter();
        Self {
            all_notes,
            page,
            file,
            at: 0,
            in_select: Vec::new(),
            mark: None,
            marks: &[],
            hit: None,
            is_found: false,
            note: notes.next().copied(),
            notes,
            html: Html::new(page.len(), most),
            open: Elements::default(),
            attributes: Attributes::default(),
            is_in_head: true,
            own_direction: None,
            tables: 0,
            own_tables: 0,
            others: 0,
            run: (0, false),
            gone: None,
            coloured: Vec::new(),
            in_paragraph: Vec::new(),
        }
    }

    /// Also gives how long the page can be while it has the marks of [`moved`].
    fn clean(mut self) -> Result<(String, All, usize), Refusal> {
        let page = self.page;
        // It stays, though a browser drops it: `html-blocks/1c68e2513c`.
        let start = page.len() - page.trim_start_matches(is_space).len();
        self.html.push(page.get(..start).unwrap_or_default());
        self.others += usize::from(start > 0);
        self.at = start;
        self.mark = self.mark.map(|(at, mark)| (at.max(start), mark));
        self.read();
        while !self.in_paragraph.is_empty() {
            self.lone_in_paragraph(true);
        }
        self.open.finish();
        self.write_tags();
        let all = match (self.tables, self.own_tables, self.others) {
            (1, 0, 0) => All::Table,
            (0, 1, 0) => All::OwnTable,
            (_, 1, _) => All::OwnTableAndOthers,
            _ => All::Other,
        };
        self.html.refusal = self.html.refusal.or(self.open.refusal);
        let (most_for_now, mut early) = (self.html.most(), self.html.early);
        // For the page without the empty ones, where all others count.
        let most = most_for_now.saturating_sub(early);
        let mut html = self.html.finish()?;
        if !self.open.insertions.is_empty() {
            let (page, more) = with_tags(&html, self.open.insertions, most_for_now)?;
            (html, early) = (page, early + more);
        }
        if early > 0 {
            html = without_empty(html)?;
            if html.len() > most {
                return Err(Refusal::TooMuchHtml);
            }
        }
        Ok((html, all, most))
    }

    /// Up to the end of `page`.
    fn read(&mut self) {
        let page = self.page;
        while self.at < page.len() && self.html.refusal.is_none() {
            let rest = page.get(self.at..).unwrap_or_default();
            let length = rest.find('<').unwrap_or(rest.len());
            self.text(rest.get(..length).unwrap_or_default());
            let before = self.at;
            self.at += length;
            if length == rest.len() {
                break;
            }
            self.mark_before_note(before);
            if self.is_of_note() {
                self.note_tag();
            } else {
                self.own_tag();
            }
            self.html.refusal = self.html.refusal.or(self.open.refusal);
        }
    }

    /// Whether the last table in a paragraph is over, and this place is right behind it.
    fn is_behind_table(&mut self) -> bool {
        // What the paragraph was in can have ended, and the paragraph with it.
        while self
            .in_paragraph
            .last()
            .is_some_and(|it| self.open.depth_written() < it.depth)
        {
            self.lone_in_paragraph(true);
        }
        let last = self.in_paragraph.last();
        last.is_some_and(|it| self.open.depth_written() == it.depth)
    }

    /// The same, or in the table and in none of its cells, from where a browser moves what comes.
    fn is_beside_table(&mut self) -> bool {
        let is_behind = self.is_behind_table();
        let last = self.in_paragraph.last();
        is_behind || last.is_some_and(|it| self.open.is_beside_cells(it.depth))
    }

    /// Nothing can come any more that is in the paragraph with the last such table, or something has.
    fn lone_in_paragraph(&mut self, is_lone: bool) {
        let Some(table) = self.in_paragraph.pop() else {
            return;
        };
        let mark = table.mark..table.mark + LONE.len();
        if is_lone && self.html.text.get(mark.clone()) == Some(FIRST) {
            self.html.text.replace_range(mark, LONE);
        }
    }

    /// Before a start tag that is there.
    fn before_start(&mut self, element: &'static Element) {
        let is_table = element.name == "table";
        if element.is_block() && !is_table && self.is_behind_table() {
            self.lone_in_paragraph(true);
        } else if (is_table || !element.is_part()) && self.is_beside_table() {
            self.lone_in_paragraph(false);
        }
    }

    /// If the mark belongs before the tag that comes now. There can be white space of the note between them, which starts at `from`.
    fn mark_before_note(&mut self, from: usize) {
        let mark = self.mark.filter(|(at, _)| (from..=self.at).contains(at));
        let Some((_, mark)) = mark.filter(|(at, _)| self.is_in_note(*at)) else {
            return;
        };
        self.mark = None;
        // A browser would move it out of there.
        if !self.open.is_in_select() && !self.open.is_among_cells() {
            self.html.push("<span");
            self.push_mark(mark);
            self.html.push("></span>");
        }
    }

    fn push_mark(&mut self, mark: &str) {
        self.mark = None;
        self.html.push(mark.strip_suffix('"').unwrap_or(mark));
        self.html.push(MARKED);
        self.html.push("\"");
    }

    /// Whether this place is in HTML of the note.
    fn is_of_note(&mut self) -> bool {
        while let Some((start, end)) = self.note {
            if self.at < end as usize {
                return self.at >= start as usize;
            }
            self.note = self.notes.next().copied();
        }
        false
    }

    /// The same for any place. Obsidian does not escape a `>` in what it writes, so where a comment or a tag of the note goes on in what the
    /// writer wrote, `&gt;` is one, by captures that are not in the corpus yet. Otherwise a comment would take the rest of the page.
    fn is_in_note(&self, at: usize) -> bool {
        let before = self
            .all_notes
            .partition_point(|(start, _)| *start as usize <= at);
        let last = before.checked_sub(1).and_then(|it| self.all_notes.get(it));
        last.is_some_and(|(_, end)| at < *end as usize)
    }

    /// From this place on.
    fn own_tags(&self, at: usize) -> OwnTags<'p> {
        OwnTags {
            page: self.page,
            notes: self.all_notes,
            at: 0,
            is_in: false,
        }
        .from(at)
    }

    /// Where a tag of the note ends in this part of it, which is no value in quotes: at the first `&gt;` of the writer, or not in there.
    fn end_in_text(&self, part: Range<usize>) -> usize {
        let text = self.page.get(part.clone()).unwrap_or_default();
        let mut ends = text.match_indices("&gt;").map(|(at, _)| part.start + at);
        ends.find(|at| !self.is_in_note(*at)).unwrap_or(part.end)
    }

    /// Text without a `<`. That is all that has to be escaped, because it is text of a page already.
    fn text(&mut self, text: &str) {
        let length = text.len();
        let is_blank = || text.chars().all(is_space);
        if text.is_empty() || (self.is_in_head && is_blank()) {
            return;
        }
        let text = if self.is_in_head {
            text.trim_start_matches(is_space)
        } else {
            text
        };
        self.text_at(text, self.at + length - text.len());
    }

    fn text_at(&mut self, text: &str, at: usize) {
        let is_blank = text.chars().all(is_space);
        // Between columns, the white space before a text stays, and only the text moves.
        let is_in_columns = self.open.last_is("colgroup");
        let (before, rest) = text.split_at(if is_in_columns {
            start_of_text(text)
        } else {
            0
        });
        if !rest.is_empty() && is_in_columns {
            if !before.is_empty() {
                self.text_at(before, at);
            }
            self.open.close_columns();
            self.write_tags();
            self.text_at(rest, at + before.len());
            return;
        }
        // A browser drops it, and nothing starts again for it.
        if text.chars().all(|it| it == '\0') {
            return;
        }
        // In a table, white space stays, and all else moves before it. What is in an element that is gone has moved with that.
        let is_beside = self.open.is_beside_own_cells();
        let stays = is_beside && self.gone.is_none() && (is_in_columns || self.is_blank_run(at));
        let leaves = is_beside && !stays;
        // White space counts beside a table, but not in it.
        let is_blank = is_blank && !leaves;
        // White space in something that starts again is not in the table either.
        let is_in_table = is_blank && self.open.depth_written() == self.open.depth();
        if self.is_behind_table() || !is_in_table && self.is_beside_table() {
            self.lone_in_paragraph(false);
        }
        self.before_text(is_blank || stays);
        if self.open.depth() == 0 || !is_blank && self.is_outermost() {
            self.others += 1;
        }
        self.push_beside_cells(text, leaves);
    }

    /// Text, of which it is known whether it was right in a table and does not stay there. If one is gone that was between this text and the
    /// last one, a browser would take both for one text, and move all or nothing of it. So [`moved`] has to know which it is.
    fn push_beside_cells(&mut self, text: &str, leaves: bool) {
        self.html
            .push_for_now(if leaves { moved::START } else { "" });
        self.push_plain(text);
        self.html.push_for_now(if leaves { moved::END } else { "" });
    }

    /// Whether what comes now is in nothing, or in a table that is, and in no cell, from where a browser moves it.
    fn is_outermost(&self) -> bool {
        self.open.depth() == 0 || self.open.is_before_cells()
    }

    /// Text of a page, which has no NUL. What is between this text and the next one can go, such as a comment. So an entity without
    /// a `;` at the end gets one, and an `&` that starts none is one: of `&<x>lt;</x>` the page has `&amp;lt;`, and not `&lt;`.
    fn push_plain(&mut self, text: &str) {
        for part in text.split('\0') {
            let Some((end, is_entity)) = open_end(part) else {
                self.push_found(part);
                continue;
            };
            let (before, after) = part.split_at_checked(end).unwrap_or((part, ""));
            self.push_found(before);
            self.html.push(if is_entity { ";" } else { "amp;" });
            self.push_found(after);
        }
    }

    /// A `<` that is only a sign, which is text as any other.
    fn sign(&mut self, text: &'static str) {
        if self.is_beside_table() {
            self.lone_in_paragraph(false);
        }
        let is_beside_cells = self.open.is_beside_own_cells();
        if is_beside_cells {
            // So that what is behind it goes with it.
            self.is_blank_run(self.at);
        }
        self.before_text(false);
        self.others += usize::from(self.is_outermost());
        let sign = self.page.get(self.at..).map(|it| it.as_ptr() as usize);
        if self.hit.is_some() && self.hit == sign {
            self.hit = Some(text.as_ptr() as usize);
        }
        self.push_beside_cells(text, is_beside_cells);
        if self.is_found {
            // The same text can come again.
            self.hit = None;
        }
    }

    /// Right in a table, text goes by all of it up to the next thing that is none, which a browser moves or leaves there as one. This says
    /// whether it is only white space. A `<` that starts no tag is text, as in [`Cleaner::note_tag`], and a `</>` is nothing at all. Comments
    /// and all tags are something, also if they are not on the page.
    fn is_blank_run(&mut self, start: usize) -> bool {
        if start < self.run.0 {
            return self.run.1;
        }
        let (mut at, mut is_blank) = (start, true);
        loop {
            let rest = self.page.get(at..).unwrap_or_default();
            let length = rest.find('<').unwrap_or(rest.len());
            is_blank = is_blank && is_blank_text(rest.get(..length).unwrap_or_default());
            at += length;
            let after = rest.get(length + 1..).filter(|_| self.is_in_note(at));
            let Some(after) = after else {
                break;
            };
            let is_tag = |it: char| it.is_ascii_alphabetic() || matches!(it, '!' | '?' | '/');
            if after.starts_with("/>") {
                at += "</>".len();
            } else if after == "/" || !after.starts_with(is_tag) {
                is_blank = false;
                at += 1;
            } else {
                break;
            }
        }
        self.run = (at, is_blank);
        is_blank
    }

    /// The text that is looked for can be in this one.
    fn push_found(&mut self, text: &str) {
        let at = self
            .hit
            .and_then(|hit| hit.checked_sub(text.as_ptr() as usize));
        let Some((before, after)) = at
            .filter(|at| *at < text.len())
            .and_then(|at| text.split_at_checked(at))
        else {
            self.html.push(text);
            return;
        };
        self.html.push(before);
        // In a character reference it is not on the page.
        if !is_in_entity(text, before.len()) {
            self.is_found = true;
            self.html.push(HIT.encode_utf8(&mut [0; 4]));
        }
        self.html.push(after);
    }

    fn before_text(&mut self, is_blank: bool) {
        self.is_in_head = false;
        self.open.text(is_blank);
        self.write_tags();
    }

    /// Those that a browser would think of here.
    fn write_tags(&mut self) {
        let tags = std::mem::take(&mut self.open.tags);
        for tag in &tags {
            match *tag {
                open::Tag::Start(element) => {
                    self.html.push("<");
                    self.html.push(element.name);
                    self.html.push(">");
                }
                open::Tag::Copy(start, end) => {
                    self.html.push_again((start as usize, end as usize));
                }
                open::Tag::Early(element, 0, 0) => {
                    self.html.push_early(element.name, element.name.len() + 2);
                    self.html.push("<");
                    self.html.push(element.name);
                    self.html.push(">");
                }
                open::Tag::Early(element, start, end) => {
                    self.html.push_early(element.name, (end - start) as usize);
                    self.html.push_again((start as usize, end as usize));
                }
                open::Tag::End(element) => self.push_end(element),
            }
        }
        // For the next ones, without a new request for memory.
        self.open.tags = tags;
        self.open.tags.clear();
    }

    /// What was written since then is the tag of the last element that started.
    fn started(&mut self, element: &Element, from: usize) {
        let tag = self.html.text.get(from..).unwrap_or_default();
        if element.name == "code" && language(tag.trim_end_matches('>')).is_some() {
            if self.coloured.try_reserve(1).is_err() {
                self.html.refusal = Some(Refusal::OutOfMemory);
                return;
            }
            self.coloured.push(offset(from));
        }
        if !element.is_void() {
            let tag = (offset(from), offset(self.html.text.len()));
            self.open.set_tag(tag, &self.html.text);
        }
    }

    fn push_end(&mut self, element: &Element) {
        self.html.push("</");
        self.html.push(element.name);
        self.html.push(">");
    }

    /// A tag of the writer stays as it is, if a browser does not drop it.
    fn own_tag(&mut self) {
        let rest = self.page.get(self.at..).unwrap_or_default();
        self.is_in_head &= rest.starts_with("</");
        let is_icon = rest.starts_with("<svg");
        let length = if is_icon {
            rest.find("</svg>").map(|at| at + "</svg>".len())
        } else {
            rest.find('>').map(|at| at + 1)
        };
        let length = length.unwrap_or(rest.len());
        let tag = rest.get(..length).unwrap_or_default();
        let mark = self.mark.and_then(|(at, mark)| {
            // Right behind the tag it belongs to what comes then.
            let name = at.checked_sub(self.at);
            let name = name.filter(|it| (1..tag.len()).contains(it))?;
            Some((tag.split_at_checked(name)?, mark))
        });
        self.at += length;
        if is_icon {
            if self.open.is_in_select() {
                return;
            }
            self.before_text(false);
            self.html.push(tag);
            return;
        }
        // The start of the code is in a comment of the note, or in something else of it that goes.
        if rest.starts_with(COPY_BUTTON) && !self.open.last_is("pre") {
            self.at += COPY_BUTTON.len() - length;
            return;
        }
        let name = tag.trim_start_matches(['<', '/']);
        let name = name.split([' ', '>']).next().unwrap_or_default();
        // The writer has no others.
        let Some(element) = Element::find(name) else {
            return;
        };
        if tag.starts_with("</") {
            // Its start is in a comment of the note, and before the body a browser drops such an end.
            if self.is_shown_at_end(element) && !self.is_in_head {
                self.end(element, false);
            }
        } else if self.is_shown_at_start(element) && self.start(element, false) {
            let from = self.html.text.len();
            let mut tag = tag;
            if let Some(((name, others), mark)) = mark {
                self.html.push(name);
                self.push_mark(mark);
                tag = others;
            }
            tag = self.push_marks(tag);
            if has_direction_by_parent(element.name) {
                // It is always the last thing in the tag.
                let tag = tag.trim_end_matches('>');
                self.html.push(tag.strip_suffix(DIRECTION).unwrap_or(tag));
                self.push_direction_by_parent(None, self.open.depth_around());
                self.html.push(">");
            } else {
                self.html.push(tag);
            }
            self.started(element, from);
            self.skip_embed(from);
        }
    }

    /// The start of this rest of a tag that ends here, with the marks that belong there. Returns what is behind them.
    fn push_marks(&mut self, tag: &'p str) -> &'p str {
        let mut start = self.at - tag.len();
        let first = self.marks.partition_point(|it| (it.at as usize) < start);
        let mut rest = tag;
        for mark in self.marks.get(first..).unwrap_or_default() {
            let at = mark.at as usize;
            if at >= self.at {
                break;
            }
            let Some((before, after)) = rest.split_at_checked(at - start) else {
                break;
            };
            self.html.push(before);
            mark.each_piece(&mut |piece| self.html.push(piece));
            (rest, start) = (after, at);
        }
        rest
    }

    /// Goes on at the end of the embed whose tag is there in `html`, if it is in code with a language: [`with_what_is_inside`] has only the
    /// text of a link for it. What is in it could end the paragraph around it, and then be behind it.
    fn skip_embed(&mut self, from: usize) {
        let html = &self.html.text;
        let tag = html.get(from..).unwrap_or_default();
        let is_text = || text_of_embed(tag).is_some_and(|it| it != ("", None));
        let is_coloured = |tag: (u32, u32)| self.coloured.binary_search(&tag.0).is_ok();
        let is_embed = tag.get(1..).and_then(embed).is_some();
        if !is_embed || !is_text() || !self.open.tags_of("code").any(is_coloured) {
            return;
        }
        let rest = self.page.get(self.at..).unwrap_or_default();
        // The writer ends all that it starts there, and in texts and values no `<` stays.
        let mut open = 1_usize;
        for (at, _) in rest.match_indices("span") {
            let before = rest.get(..at).unwrap_or_default();
            if before.ends_with('<') {
                open += 1;
            } else if before.ends_with("</") {
                open -= 1;
            }
            if open == 0 {
                self.at += at - "</".len();
                return;
            }
        }
    }

    /// Whether a tag of the writer goes on the page. In a `select` only its text does, as with the elements of the note: not all
    /// browsers read others there. A checkbox ends the `select`.
    fn is_shown_at_start(&mut self, element: &'static Element) -> bool {
        let is_in_select = self.open.is_in_select();
        if element.is_void() {
            return !is_in_select || matches!(element.name, "hr" | "input");
        }
        if is_in_select || !self.in_select.is_empty() {
            if self.in_select.try_reserve(1).is_err() {
                self.html.refusal = Some(Refusal::OutOfMemory);
                return false;
            }
            self.in_select.push((element, !is_in_select));
        }
        !is_in_select
    }

    /// The end tag of one that is not there would end another one with its name. The `select` can have ended by then.
    fn is_shown_at_end(&mut self, element: &Element) -> bool {
        match self.in_select.pop() {
            Some((last, is_shown)) if last.name == element.name => is_shown,
            // One from before the first `select`.
            _ => {
                self.in_select.clear();
                true
            }
        }
    }

    /// Whether the tag that is read is that of a field that nobody sees.
    fn is_hidden(&self, element: &Element) -> bool {
        let value = self.attributes.find(self.page, "type");
        element.name == "input"
            && value
                .and_then(|it| decoded(it, Rules::Attribute).ok())
                .is_some_and(|it| it.eq_ignore_ascii_case("hidden"))
    }

    /// Says whether a start tag stays.
    fn start(&mut self, element: &'static Element, is_of_note: bool) -> bool {
        self.is_in_head = false;
        // Also if it is in something that moves out of the table: how a browser reads a tag is by the table then.
        let is_by_table = is_of_note && self.open.is_among_cells() && !self.open.is_in_select();
        if is_by_table && self.is_hidden(element) {
            self.start_hidden(element);
            return true;
        }
        self.others += usize::from(self.open.is_before_cells() && !element.is_part());
        self.before_start(element);
        let is_table = is_of_note && element.name == "table";
        let in_paragraph = is_table.then(|| self.open.last_in_paragraph()).flatten();
        let is_there = self.open.start(element, is_of_note);
        let is_first = |end: &usize| *end == self.html.text.len();
        if let Some((name, _)) = in_paragraph.filter(|(_, end)| is_there && is_first(end)) {
            self.start_in_paragraph(name);
        }
        // Another cell can end the one that the paragraph was in.
        while is_there && !is_table && element.is_part() && self.is_behind_table() {
            self.lone_in_paragraph(true);
        }
        self.write_tags();
        if !is_there {
            return false;
        }
        self.end_gone(element.is_part());
        if self.open.depth() == usize::from(!element.is_void()) {
            if is_of_note && element.name == "table" {
                self.tables += 1;
            } else if element.name == "table" {
                self.own_tables += 1;
            } else {
                self.others += 1;
            }
        }
        true
    }

    /// Before something in a text that does not go on the page. For a browser it is there: what is still open though its block has ended
    /// starts again before it, and all that follows is in that. Here it waits for that: a format with nothing in it can be seen, as `code`.
    fn leave_out(&mut self) {
        if self.open.count_waiting() == 0 {
            return;
        }
        self.is_in_head = false;
        self.open.again_for_nothing();
    }

    /// A hidden field in a table and in no cell of it, which goes where it is: in the table, or in what moves out of it. Also in
    /// something that is not on the page.
    fn start_hidden(&mut self, element: &'static Element) {
        self.open.close_columns();
        let stays = self.gone.is_none() && self.open.is_beside_own_cells();
        if !stays {
            self.others += usize::from(self.open.is_before_cells());
            self.before_start(element);
            self.open.write_early(false);
        }
        self.write_tags();
        self.html
            .push_for_now(if stays { moved::STAYS } else { "" });
    }

    /// A table has started there, as the first thing in this element.
    fn start_in_paragraph(&mut self, element: &'static str) {
        if self.in_paragraph.try_reserve(1).is_err() {
            self.html.refusal = Some(Refusal::OutOfMemory);
            return;
        }
        self.in_paragraph.push(InParagraph {
            element,
            depth: self.open.depth_around(),
            mark: 0,
        });
    }

    fn end(&mut self, element: &'static Element, is_of_note: bool) {
        if self.is_behind_table() {
            let last = self.in_paragraph.last();
            if last.is_some_and(|it| element.name == "p" || element.name == it.element) {
                self.lone_in_paragraph(true);
            }
        } else if element.name == "p" && self.is_beside_table() {
            // It makes a paragraph, which goes before the table.
            self.lone_in_paragraph(false);
        }
        let end = self.open.end(element, is_of_note);
        self.end_gone(false);
        self.write_tags();
        if end == End::Paragraph && !self.open.is_in_select() {
            // The first one ends the paragraph that the table is in for Obsidian. A second one makes an empty one there too.
            let is_of_table = self.open.take_table_in_paragraph();
            self.open.write_early(false);
            self.write_tags();
            self.html.push("<p");
            if is_of_note || !is_of_table {
                self.push_direction_by_parent(None, self.open.depth());
            }
            self.html.push("></p>");
            self.others += usize::from(self.is_outermost());
        }
    }

    /// A part of the table that starts ends what does not belong there, and so does the end of what that is in.
    fn end_gone(&mut self, is_part: bool) {
        let depth = self.open.depth();
        self.gone = self.gone.take().filter(|it| !is_part && it.1 <= depth);
    }

    /// Each tag ends the columns, but for those of columns themselves, also if it is not on the page.
    fn close_columns(&mut self, name: &str) {
        if !["col", "colgroup"]
            .iter()
            .any(|it| it.eq_ignore_ascii_case(name))
        {
            self.open.close_columns();
            self.write_tags();
        }
    }

    /// What starts with a `<` of the note.
    fn note_tag(&mut self) {
        let page = self.page;
        let rest = page.get(self.at..).unwrap_or_default();
        let after = rest.get(1..).unwrap_or_default();
        if after.starts_with("!--") {
            self.at += comment(rest, |at| !self.is_in_note(self.at + at));
            return;
        }
        let name = after.strip_prefix('/').unwrap_or(after);
        if name.starts_with(|it: char| it.is_ascii_alphabetic()) {
            let Some(tag) = self.read_tag() else {
                // It has no end, and all of the rest is in it.
                self.at = page.len();
                return;
            };
            self.at = tag.end;
            if tag.is_end {
                self.note_end(&tag);
            } else {
                self.note_start(&tag);
            }
        } else if after == "/" {
            // Nothing is behind it, so it is text.
            self.sign("&lt;/");
            self.at = page.len();
        } else if after.starts_with(['!', '?', '/']) {
            // For a browser this is a comment, whatever it is for others.
            self.at += rest.find('>').map_or(rest.len(), |at| at + 1);
        } else {
            self.sign("&lt;");
            self.at += 1;
        }
    }

    /// A tag from its `<`, with its attributes.
    fn read_tag(&mut self) -> Option<Tag> {
        let page = self.page;
        let skip = |from: usize, is_part: fn(char) -> bool| {
            let rest = page.get(from..).unwrap_or_default();
            page.len() - rest.trim_start_matches(is_part).len()
        };
        let starts = |at: usize, with: char| page.get(at..).is_some_and(|it| it.starts_with(with));
        let is_end = starts(self.at + 1, '/');
        let start = self.at + 1 + usize::from(is_end);
        let is_in_name = |it| !is_space(it) && !matches!(it, '/' | '>');
        let mut at = skip(start, is_in_name);
        let name = start..at;
        self.attributes.0.clear();
        let mut tags = self.own_tags(at);
        loop {
            let before = at;
            at = skip(at, |it| is_space(it) || it == '/');
            let is_escaped = page.get(at..).is_some_and(|it| it.starts_with("&gt;"));
            let is_escaped = is_escaped && !self.is_in_note(at);
            if starts(at, '>') || is_escaped {
                let is_closed = page.get(before..at).is_some_and(|it| it.ends_with('/'));
                return Some(Tag {
                    name,
                    is_end,
                    is_closed,
                    end: at + if is_escaped { "&gt;".len() } else { 1 },
                });
            }
            // An `=` at the start is a part of the name.
            let first = at + usize::from(starts(at, '='));
            let name_end = skip(first, |it| !is_space(it) && !matches!(it, '/' | '>' | '='));
            let name_end = self.end_in_text(first..name_end);
            if name_end >= page.len() {
                return None;
            }
            let name = at..name_end;
            // Asked for each, so that the next one does not go through the page from the start of the tag again.
            let is_of_writer = tags.are_at(name.start);
            let mut value = name_end..name_end;
            at = name_end;
            let equals = skip(name_end, is_space);
            if starts(equals, '=') {
                let start = skip(equals + 1, is_space);
                let quote = page.get(start..)?.chars().next()?;
                if matches!(quote, '"' | '\'') {
                    value = start + 1..self.end_of_value(start + 1, quote, tags)?;
                    at = value.end + 1;
                } else {
                    // `a=>` has no value.
                    let end = skip(start, |it| !is_space(it) && it != '>');
                    value = start..self.end_in_text(start..end);
                    at = value.end;
                }
            }
            // Obsidian gives the writer's elements theirs later, so a tag that goes on into one of these does not take it.
            let is_direction = page.get(name.start..at) == Some(DIRECTION.trim_start());
            if is_direction && is_of_writer {
                continue;
            }
            if self.attributes.0.len() < MOST_ATTRIBUTES {
                if self.attributes.0.try_reserve(1).is_err() {
                    self.html.refusal = Some(Refusal::OutOfMemory);
                    return None;
                }
                self.attributes.0.push((name, value));
            }
        }
    }

    /// Where a value of the note ends that starts here, behind this quotation mark. The next one that the author typed ends it, also behind a blank
    /// line, as in Obsidian. The directions of the writer are not there yet for Obsidian. Any other quotation mark of the writer would end the
    /// value there. Here the value has no end then, as when there is none at all, and the first one of the page counts: whatever that is, all of
    /// the text behind it is shown.
    fn end_of_value(&self, start: usize, quote: char, mut tags: OwnTags<'p>) -> Option<usize> {
        let quotes = self.page.get(start..)?.match_indices(quote);
        let mut first = None;
        // Both of its marks, unless it starts before the value: then the tag of the note has this direction itself.
        let is_of_direction = |at: usize| {
            let before = self.page.get(start..at).unwrap_or_default();
            let is_behind = |sign: &str| {
                let parts = DIRECTION.rsplit_once(sign).unwrap_or_default();
                before.ends_with(parts.0)
            };
            is_behind("\"auto\"") || is_behind("\"")
        };
        for (at, _) in quotes {
            let at = start + at;
            if !tags.are_at(at) {
                return Some(at);
            }
            first = first.or(Some(at));
            if !is_of_direction(at) {
                break;
            }
        }
        first
    }

    /// The value of an attribute, without the directions of the writer that are in it.
    fn without_directions(
        &self,
        value: Range<usize>,
        tags: &mut OwnTags<'p>,
    ) -> Result<Cow<'p, str>, Refusal> {
        let page = self.page;
        let text = page.get(value.clone()).unwrap_or_default();
        // The same can be in a text, where the author typed it.
        let is_of_writer = |(at, _): &(usize, &str)| tags.are_at(value.start + at);
        let mut directions = text
            .match_indices(DIRECTION)
            .filter(is_of_writer)
            .peekable();
        if directions.peek().is_none() {
            return Ok(Cow::Borrowed(text));
        }
        let mut left = String::new();
        let room = left.try_reserve(text.len());
        room.map_err(|_| Refusal::OutOfMemory)?;
        let mut from = 0;
        for (at, direction) in directions {
            left.push_str(text.get(from..at).unwrap_or_default());
            from = at + direction.len();
        }
        left.push_str(text.get(from..).unwrap_or_default());
        Ok(Cow::Owned(left))
    }

    fn note_end(&mut self, tag: &Tag) {
        let page = self.page;
        let name = page.get(tag.name.clone()).unwrap_or_default();
        if name.eq_ignore_ascii_case("br") {
            if let Some(element) = Element::find("br") {
                self.attributes.0.clear();
                self.write_start(element);
            }
            return;
        }
        if !name.eq_ignore_ascii_case("template") {
            self.close_columns(name);
        }
        let Some(element) = Element::find(name) else {
            if let Some((it, _, count)) = &mut self.gone {
                let is_same = |it: &str| it.eq_ignore_ascii_case(name);
                *count -= usize::from(page.get(it.clone()).is_some_and(is_same));
            }
            self.gone = self.gone.take().filter(|it| it.2 > 0);
            if let Some(name) = left_out(name) {
                self.open.end_left_out(name);
            }
            return;
        };
        // Before the body, a browser drops it, and the white space after it.
        if element.is_void() || element.is_text() || self.is_in_head {
            return;
        }
        self.end(element, true);
    }

    fn note_start(&mut self, tag: &Tag) {
        let page = self.page;
        let name = page.get(tag.name.clone()).unwrap_or_default();
        let is = |it: &str| name.eq_ignore_ascii_case(it);
        let is_of_head = OF_HEAD.iter().any(|it| is(it)) || is("template") || is("title");
        let was_in_head = self.is_in_head;
        self.is_in_head &= is_of_head;
        if !is("html") && !is("template") {
            self.close_columns(name);
        }
        if let Some((name, can_nest)) = GONE.iter().find(|(it, _)| is(it)) {
            if *name == "iframe" {
                self.frame();
            }
            let is_drawing = matches!(*name, "svg" | "math");
            if is_drawing || *name == "xmp" {
                self.leave_out();
            }
            if !(is_drawing && tag.is_closed) {
                self.skip(name, *can_nest, is_drawing);
            }
            return;
        }
        if is("plaintext") {
            self.at = page.len();
            return;
        }
        let name = if is("image") { "img" } else { name };
        let Some(element) = Element::find(name) else {
            // What starts again before it has moved with it, and is around it.
            let is_beside = self.open.is_beside_own_cells();
            let is_empty = EMPTY.iter().any(|it| is(it));
            let is_any =
                !is_of_head && left_out(name).is_none() && !NOT_IN_TEXT.iter().any(|it| is(it));
            if is_any && (is("embed") || is("keygen") || !is_empty) {
                self.leave_out();
            }
            if let Some((it, _, count)) = &mut self.gone {
                *count += usize::from(page.get(it.clone()).is_some_and(is));
            } else if is_beside && !is_of_head && !is_empty {
                self.gone = Some((tag.name.clone(), self.open.depth(), 1));
            }
            if let Some(name) = left_out(name).filter(|_| !self.open.is_in_select()) {
                self.open.leave_out(name);
            }
            return;
        };
        // By `raw-html/boundary-tag-is-attribute`.
        if self.attributes.find(page, "is").is_some() {
            if element.is_in_text() {
                self.leave_out();
            }
            if !element.is_void() {
                self.skip(name, true, false);
            }
            return;
        }
        if !element.is_text() {
            self.write_start(element);
            return;
        }
        let is_there = !(was_in_head && element.name == "title") && !self.open.is_in_select();
        if is_there {
            self.open.close_columns();
            self.others += usize::from(self.is_outermost());
            self.before_start(element);
            self.open.write_early(false);
            self.write_tags();
            self.push_start(element);
        }
        let start = self.at;
        let end = self.skip(name, false, false);
        if !is_there {
            return;
        }
        // The tags of the writer are text there. Obsidian adds the directions later, by `html-blocks/4768a7e1e1`.
        let content = page.get(start..end).unwrap_or_default();
        for part in content.split(" dir=\"auto\"") {
            for (index, part) in part.split('<').enumerate() {
                self.html.push(if index > 0 { "&lt;" } else { "" });
                self.push_plain(part);
            }
        }
        self.push_end(element);
    }

    /// Goes on after the end tag, or at the end of the page. Returns where the content ends. A drawing also ends where a
    /// tag of the writer starts, as most of them do that for a browser.
    fn skip(&mut self, name: &str, can_nest: bool, is_drawing: bool) -> usize {
        let page = self.page;
        let mut depth = 1;
        let has_name = |at: usize| {
            let end = at + name.len();
            let is_it = page
                .get(at..end)
                .is_some_and(|it| it.eq_ignore_ascii_case(name));
            let after = page.get(end..).and_then(|it| it.chars().next());
            is_it && after.is_none_or(|it| is_space(it) || matches!(it, '/' | '>'))
        };
        while let Some(length) = page.get(self.at..).and_then(|it| it.find('<')) {
            let tag = self.at + length;
            self.at = tag;
            if is_drawing && !self.is_of_note() {
                return tag;
            }
            self.at = tag + 1;
            if page.as_bytes().get(tag + 1) == Some(&b'/') && has_name(tag + 2) {
                depth -= 1;
            } else if can_nest && has_name(tag + 1) {
                depth += 1;
            }
            if depth == 0 {
                self.at = tag;
                self.at = self.read_tag().map_or(page.len(), |tag| tag.end);
                return tag;
            }
        }
        self.at = page.len();
        self.at
    }

    fn write_start(&mut self, element: &'static Element) {
        if self.start(element, true) {
            let from = self.html.text.len();
            self.push_start(element);
            self.started(element, from);
        }
    }

    /// With its attributes that are allowed.
    fn push_start(&mut self, element: &'static Element) {
        self.html.push("<");
        self.html.push(element.name);
        let attributes = std::mem::take(&mut self.attributes);
        let mut is_callout = false;
        // They are in the order of the page.
        let mut tags = self.own_tags(attributes.0.first().map_or(0, |(name, _)| name.start));
        for (index, (name, value)) in attributes.0.iter().enumerate() {
            let text = |it: &Range<usize>| self.page.get(it.clone()).unwrap_or_default();
            let name = text(name);
            let mut before = attributes.0.iter().take(index);
            if before.any(|(it, _)| text(it).eq_ignore_ascii_case(name)) {
                continue;
            }
            let value = self.without_directions(value.clone(), &mut tags);
            let value = value.as_deref().map_err(|refusal| *refusal);
            match value.and_then(|it| decoded(it, Rules::Attribute)) {
                Ok(value) => is_callout |= self.push_attribute(element, name, &value),
                Err(refusal) => self.html.refusal = Some(refusal),
            }
        }
        self.attributes = attributes;
        let own = self.own_direction.take();
        match element.name {
            "a" => self.html.push(NEW_WINDOW),
            "img" => self.html.push(r#" referrerpolicy="no-referrer""#),
            _ => {}
        }
        // One that Obsidian writes is there instead of that of the note.
        match element.name {
            "p" | "li" if is_callout => self.html.push(KEPT_DIRECTION),
            "p" | "li" => self.push_direction_by_parent(own, self.open.depth_around()),
            it if is_callout && !matches!(it, "a" | "img") => self.html.push(DIRECTION),
            it if has_direction(it) => self.html.push(DIRECTION),
            _ => {
                if let Some(own) = own {
                    self.html.push_attribute("dir", own);
                    self.html
                        .push(if element.is_cell() { OWN_CELL } else { "" });
                }
            }
        }
        let depth = self.open.depth_around();
        let table = self.in_paragraph.last_mut();
        if let Some(table) = table.filter(|it| element.name == "table" && it.depth == depth) {
            table.mark = self.html.text.len();
            self.html.push(FIRST);
        }
        self.html.push(">");
    }

    /// Of a `p` or an `li` at this depth, as the last thing in its tag. What it is to be is said at the end, by
    /// [`with_directions_by_parents`]: one with a space behind it is that of the note, which only counts in an element with a
    /// `dir`, or [`KEPT_DIRECTION`], or [`OWN_AUTO`].
    fn push_direction_by_parent(&mut self, own: Option<&'static str>, depth: usize) {
        if self.open.is_in_left_out(depth) {
            self.html.push(KEPT_DIRECTION);
            return;
        }
        match own.filter(|it| *it != "auto") {
            Some(own) => {
                self.html.push_attribute("dir", own);
                self.html.push(" ");
            }
            // With `auto` of the note it stays too.
            None if own.is_some() => self.html.push(OWN_AUTO),
            None => self.html.push(DIRECTION),
        }
    }

    /// The classes of a `code` with a language, by captures that are not in the corpus yet: that comes last, in small letters, and no second
    /// one stays. One whose name has other characters stays, and `language-none` is behind it.
    fn push_language(&mut self, value: &str) {
        let is_language = |it: &&str| {
            let name = it.strip_prefix(LANGUAGE).unwrap_or_default();
            let is_part = |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_');
            !name.is_empty() && name.chars().all(is_part)
        };
        let names = || value.split(is_space).filter(|it| !it.is_empty());
        self.html.push(" class=\"");
        for name in names().filter(|it| !is_language(it) && !is_own_class(it)) {
            self.html.push_value(name);
            self.html.push(" ");
        }
        let name = names().find(is_language).unwrap_or("language-none");
        name.chars().for_each(|it| self.html.push_lower_case(it));
        self.html.push(" is-loaded\"");
    }

    /// If it is allowed. `value` is what it means. White space around it goes, but not in `value`, by captures that are not in the corpus yet. Says whether it makes a callout.
    fn push_attribute(&mut self, element: &Element, name: &str, value: &str) -> bool {
        let mut lower = [0; 32];
        let lower = lower.get_mut(..name.len()).map(|it| {
            it.copy_from_slice(name.as_bytes());
            it.make_ascii_lowercase();
            &*it
        });
        // None that is allowed is longer, but for those of `data-`.
        if let Some(rest) = starts_with_data(name) {
            let is_part =
                |it: char| it.is_ascii_alphanumeric() || matches!(it, '-' | '_' | '.' | ':');
            let start = rest.get(..DATA_START.len()).unwrap_or_default();
            let is_own = DATA.iter().any(|it| it.eq_ignore_ascii_case(rest))
                || start.eq_ignore_ascii_case(DATA_START);
            if !rest.is_empty() && rest.chars().all(is_part) && !is_own {
                self.html.push(" data-");
                rest.chars().for_each(|it| self.html.push_lower_case(it));
                self.html.push("=\"");
                self.html.push_value(value.trim_matches(is_white_space));
                self.html.push("\"");
            }
            return false;
        }
        let Some(name) = lower.and_then(|it| std::str::from_utf8(it).ok()) else {
            return false;
        };
        let Some(kind) = allowed(element.name, name) else {
            return false;
        };
        let value = if name == "value" {
            value
        } else {
            value.trim_matches(is_white_space)
        };
        let is_kept = match kind {
            Value::Any => true,
            Value::NoProgram => !is_program(without_blanks(value)),
            Value::Role => {
                let is_one = |it: &str| ROLES.iter().any(|role| role.eq_ignore_ascii_case(it));
                !value.split(is_white_space).any(is_one)
            }
            Value::Link => !is_program(without_blanks(value)),
            // As the images of Markdown, by `link-html/tag-picture`. For a sound and a video it is a guess.
            Value::Poster if is_program(without_blanks(value)) => false,
            Value::Media | Value::Poster => match (self.file)(value) {
                Ok(None) => is_allowed(value, &MEDIA) && !is_program_as_media(value),
                Ok(Some(address)) => {
                    if let Some(address) = address {
                        self.html.push_attribute(name, &address);
                    }
                    false
                }
                Err(refusal) => {
                    self.html.refusal = Some(refusal);
                    false
                }
            },
            // Those with `data:` have a `,` too, but no scheme after it.
            Value::MediaSet => {
                let mut parts = value.split(|it| is_space(it) || it == ',');
                !is_program(without_blanks(value)) && parts.all(|it| is_allowed(it, &MEDIA))
            }
            Value::Name => !IDS.iter().any(|it| value.starts_with(it)),
            Value::OneOf(values) => {
                let mut values = values.iter();
                let value = values.find(|it| it.eq_ignore_ascii_case(value));
                if name == "dir" {
                    self.own_direction = value.copied();
                    return false;
                }
                value.is_some()
            }
            // It has no address and no value that does anything.
            Value::Query => {
                let is_part = |it: char| it.is_ascii_alphanumeric() || " ()-:,.<>=/".contains(it);
                value.chars().all(is_part)
            }
            // Obsidian leaves one alone that says that it is loaded.
            Value::Class
                if element.name == "code"
                    && value.contains(LANGUAGE)
                    && !value.split(is_space).any(|it| it == IS_LOADED) =>
            {
                self.push_language(value);
                return false;
            }
            Value::Class => {
                let names = || value.split(is_space).filter(|it| !it.is_empty());
                if names().any(is_own_class) {
                    self.push_parts(name, names().filter(|it| !is_own_class(it)), " ");
                } else {
                    self.html.push_attribute(name, value);
                }
                // So that [`language`] does not take it for one of the cleaner. For a browser it is the same.
                let length = self.html.text.len();
                if element.name == "code" && self.html.text.ends_with(" is-loaded\"") {
                    self.html.text.truncate(length - "d\"".len());
                    self.html.push("&#100;\"");
                }
                return names().any(|it| it == "callout");
            }
            Value::Style => {
                let has_height = matches!(
                    element.name,
                    "img" | "video" | "audio" | "hr" | "input" | "progress" | "meter"
                );
                match Style::read(value) {
                    Ok(style) => self.push_parts(name, style.allowed(has_height), "; "),
                    Err(refusal) => self.html.refusal = Some(refusal),
                }
                return false;
            }
        };
        if is_kept {
            self.html.push_attribute(name, value);
        }
        false
    }

    /// None at all if there are no parts.
    fn push_parts<'v>(&mut self, name: &str, parts: impl Iterator<Item = &'v str>, between: &str) {
        let mut is_any = false;
        for part in parts {
            if is_any {
                self.html.push(between);
            } else {
                self.html.push(" ");
                self.html.push(name);
                self.html.push("=\"");
            }
            is_any = true;
            self.html.push_value(part);
        }
        if is_any {
            self.html.push("\"");
        }
    }

    /// Instead of a page in a frame, a link to it, by the first decision of the maintainer. Without an address there
    /// is nothing.
    fn frame(&mut self) {
        let address = self.attributes.find(self.page, "src").unwrap_or_default();
        let address = match decoded(address, Rules::Attribute) {
            Ok(address) => address,
            Err(refusal) => {
                self.html.refusal = Some(refusal);
                return;
            }
        };
        let shown = address.trim_matches(|it| it <= ' ');
        // A browser leaves out tabs and line endings. All that `about:` has is empty or of the browser.
        let mut start = shown.chars().filter(|it| !matches!(it, '\t' | '\n' | '\r'));
        let is_empty = "about:".chars().all(|it| {
            start
                .next()
                .is_some_and(|other| other.eq_ignore_ascii_case(&it))
        });
        let link = Element::find("a").filter(|_| !shown.is_empty() && !is_empty);
        let Some(link) = link.filter(|it| self.start(it, true)) else {
            return;
        };
        self.html.push("<a");
        if !is_program(without_blanks(&address)) {
            self.html.push_attribute("href", &address);
        }
        self.html.push(r#" class="external-link""#);
        self.html.push(NEW_WINDOW);
        self.html.push(">");
        self.html.push_text(shown);
        self.end(link, true);
    }
}

const DIRECTION: &str = r#" dir="auto""#;

/// Of a `p` or an `li` that has it whatever is around it, until [`with_directions_by_parents`] takes the space off.
const KEPT_DIRECTION: &str = r#" dir="auto" "#;
/// The `auto` that the note gives to a `p` or an `li`: it stays, but around a lone table that says the direction, as elsewhere.
const OWN_AUTO: &str = " dir=\"auto\"\t";
/// How long ` dir="ltr" ` is.
const OWN_LENGTH: usize = DIRECTION.len();
const NEW_WINDOW: &str = r#" target="_blank" rel="noopener nofollow""#;

/// What has one, whatever the note says, by `html/attribute-dir-lang` of batch 11.
fn has_direction(element: &str) -> bool {
    matches!(
        element,
        "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
    )
}

fn has_direction_by_parent(element: &str) -> bool {
    matches!(element, "p" | "li")
}

/// What Obsidian has on its page and we do not. What is in it has no other element right around it there.
fn left_out(name: &str) -> Option<&'static str> {
    ["form", "dialog"]
        .into_iter()
        .find(|it| it.eq_ignore_ascii_case(name))
}

fn starts_with_data(name: &str) -> Option<&str> {
    let (start, rest) = name.split_at_checked("data-".len())?;
    start.eq_ignore_ascii_case("data-").then_some(rest)
}

/// How much white space a text has before anything else, also as references.
fn start_of_text(text: &str) -> usize {
    let mut at = 0;
    loop {
        let rest = text.get(at..).unwrap_or_default();
        let length = rest.len() - rest.trim_start_matches(is_space).len();
        at += if length > 0 {
            length
        } else {
            match entity::find(rest, Rules::Text, &mut Steps::default()) {
                Some((length, meaning)) if meaning.characters().all(is_space) => length,
                _ => return at,
            }
        };
    }
}

/// Whether a part of a text has only white space for a browser, which drops a NUL.
fn is_blank_text(text: &str) -> bool {
    let is_blank = |it: &str| it.chars().all(|it| is_space(it) || it == '\0');
    if text.contains('&') {
        decoded(text, Rules::Text).is_ok_and(|it| is_blank(&it))
    } else {
        is_blank(text)
    }
}

/// How long it is, from its `<`. `is_of_writer` says so for a place in it, see [`Cleaner::is_in_note`].
fn comment(text: &str, is_of_writer: impl Fn(usize) -> bool) -> usize {
    let inside = text.get("<!--".len()..).unwrap_or_default();
    for short in [">", "->"] {
        if inside.starts_with(short) {
            return "<!--".len() + short.len();
        }
    }
    // Not one search for each end, because one that is not there would be looked for in all of the page each time.
    let ends = inside.match_indices("--").find_map(|(at, _)| {
        let after = inside.get(at..)?.trim_start_matches('-');
        let end = after.strip_prefix('!').unwrap_or(after);
        let at = inside.len() - end.len();
        if end.starts_with('>') {
            Some(at + 1)
        } else if end.starts_with("&gt;") && is_of_writer("<!--".len() + at) {
            Some(at + "&gt;".len())
        } else {
            None
        }
    });
    ends.map_or(text.len(), |end| "<!--".len() + end)
}
