//! How much memory a note takes. The only test of its program, so that no other one is counted.
//!
//! See the numbers with `cargo test -p notesmith-ofm --test memory -- --nocapture`.

mod common;
#[path = "common/yaml.rs"]
mod yaml;

use notesmith_ofm::html::{self, Options};
use notesmith_ofm::{Files, NoFiles, Refusal, Resolver, metadata, parse};
use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::cell::Cell;

/// Whether the test is not optimized. Then it says the same on shorter notes, because it would take minutes.
const IS_SLOW: bool = cfg!(debug_assertions);
const SIZE: usize = if IS_SLOW { 1 << 16 } else { 1 << 18 };
/// Bytes for each byte of the note: one node of 24 for each, as in `>>>>`, or two for each two, as in
/// `- - - -`.
const KEPT: f64 = 24.5;
/// The same. A line takes 12 more, an item 16, and a bracket 16 with 8 while it waits for its end, in a list that
/// grows by a copy. In a short note the last part of the nodes, which is not full yet, counts for more.
const PEAK: f64 = if IS_SLOW { 30.6 } else { 29.5 };
/// Whatever the note is, by the budgets of lines, of nodes and of markers. Each line can be an item.
const MOST: usize = 210 << 20;

/// Counts what is in use, and the most that was. The parser itself has no `unsafe` code, but there
/// is no other way to count.
struct Counting;

// Each thread has its own, because the program around the test uses memory whenever it likes, such as
// for its message after 60 seconds.
thread_local! {
    static USED: Cell<usize> = const { Cell::new(0) };
    static PEAK_USED: Cell<usize> = const { Cell::new(0) };
    /// There is no memory beyond this.
    static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
    /// How many requests there were, and the one that fails.
    static REQUESTS: Cell<usize> = const { Cell::new(0) };
    static FAILING: Cell<usize> = const { Cell::new(usize::MAX) };
}

fn has(bytes: usize) -> bool {
    let request = REQUESTS.get();
    REQUESTS.set(request.wrapping_add(1));
    request != FAILING.get() && USED.get().saturating_add(bytes) <= LIMIT.get()
}

fn add(bytes: usize) {
    let used = USED.get().saturating_add(bytes);
    USED.set(used);
    PEAK_USED.set(used.max(PEAK_USED.get()));
}

/// Some of it can be from another thread.
fn remove(bytes: usize) {
    USED.set(USED.get().saturating_sub(bytes));
}

// SAFETY: everything is passed on to the allocator of the system as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !has(layout.size()) {
            return std::ptr::null_mut();
        }
        add(layout.size());
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, start: *mut u8, layout: Layout) {
        remove(layout.size());
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(start, layout) }
    }

    /// Counts the old and the new place, as both can be there until the copy is done.
    unsafe fn realloc(&self, start: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // Also for one that is cut, which can fail too.
        if !has(if size > layout.size() { size } else { 0 }) {
            return std::ptr::null_mut();
        }
        add(size);
        remove(layout.size());
        // SAFETY: the caller keeps the rules of `realloc`.
        unsafe { System.realloc(start, layout, size) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

/// What a note has kept and what it took at most, in bytes.
fn measure(text: &str) -> (Result<(), Refusal>, usize, usize) {
    let before = USED.get();
    PEAK_USED.set(before);
    let note = parse(text);
    let kept = USED.get() - before;
    let peak = PEAK_USED.get() - before;
    (note.map(drop), kept, peak)
}

#[test]
fn memory_is_bounded() {
    let mut counted = Vec::<u8>::with_capacity(1000);
    let before = USED.get();
    PEAK_USED.set(before);
    counted.reserve_exact(3000);
    assert_eq!(PEAK_USED.get() - before, 3000, "both places count");
    assert_eq!(USED.get() - before, 2000);
    let used = USED.get();
    let (other_starts, start) = std::sync::mpsc::channel::<()>();
    let (go, may_go) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || {
        let more = vec![1_u8; 1 << 20];
        other_starts.send(()).unwrap();
        may_go.recv().unwrap();
        more.len()
    });
    start.recv().unwrap();
    assert!(USED.get() < used + (1 << 16), "another thread counts");
    go.send(()).unwrap();
    other.join().unwrap();

    let deep = common::deep(SIZE);
    let mut patterns = [common::all(SIZE), deep.clone()].concat();
    let deep: Vec<_> = deep.iter().map(|(name, _)| *name).collect();
    // What is dropped is only text, but there are many of them.
    patterns.retain(|(name, _)| !IS_SLOW || !name.starts_with("dropped"));
    patterns.push(("20 MiB in one line", "iVBORw0KGgo".repeat((20 << 20) / 11)));
    // Its second part of nodes is not half full, and must be cut to size.
    patterns.push(("a small note", "\\*".repeat(6_000)));
    for (name, text) in &patterns {
        let (result, kept, peak) = measure(text);
        let per_byte = |bytes: usize| bytes as f64 / text.len() as f64;
        let (kept, peak) = (per_byte(kept), per_byte(peak));
        println!("{name:<30} keeps {kept:5.2} and takes {peak:5.2} for each byte");
        let is_refused = result == Err(Refusal::TooMuchWork) && deep.contains(name);
        assert!(result.is_ok() || is_refused, "{name}");
        assert!(kept <= KEPT, "{name} keeps {kept}");
        // A small note takes a whole part of nodes for a moment.
        assert!(text.len() < SIZE / 2 || peak <= PEAK, "{name} takes {peak}");
    }
    for (text, refusal) in [
        ("a\n".repeat(4_300_000), Refusal::TooManyLines),
        ("\\*".repeat(4_300_000), Refusal::TooManyNodes),
        ("`\\a``\\".repeat(2_200_000), Refusal::TooManyMarkers),
        ("-\n".repeat(1 << 22), Refusal::TooManyNodes),
    ] {
        let (result, kept, peak) = measure(&text);
        println!("{refusal:?} takes {} MiB", peak >> 20);
        assert_eq!(result, Err(refusal));
        assert_eq!(kept, 0);
        assert!(peak <= MOST);
    }
    // Neither lines nor texts of a plain note come near the budget of nodes.
    let (result, kept, _) = measure(&"a\n".repeat(4_000_000));
    assert_eq!(result, Ok(()));
    assert!(kept < 1024, "{kept}");
    // The list of runs is of one paragraph. All of them would be 4 bytes for each byte.
    let paragraph = format!("````{}a````\n\n", "a`".repeat(500));
    let text = paragraph.repeat(SIZE / paragraph.len());
    let (_, _, peak) = measure(&text);
    assert!(peak <= text.len(), "{peak} for {}", text.len());
    pages();
    drafts();
    embedded_notes();
    properties();
    files();
    without_memory();
    each_request_fails();
}

/// Each request for memory fails once, while all others work. So none can count on one before it, and what does not ask
/// in a way that can fail aborts this test. The last note that it names is the one.
///
/// A [`Resolver`](notesmith_ofm::Resolver) is not part of it, nor is [`Files`], which has no way to say so.
fn each_request_fails() {
    fn try_each<T: PartialEq + std::fmt::Debug>(make: impl Fn() -> Result<T, Refusal>) -> usize {
        REQUESTS.set(0);
        let expected = make();
        let count = REQUESTS.get();
        for request in 0..count {
            REQUESTS.set(0);
            FAILING.set(request);
            let result = make();
            FAILING.set(usize::MAX);
            // A copy that only saves memory can be left out, but nothing else can.
            assert!(
                result == Err(Refusal::OutOfMemory) || result == expected,
                "{request} of {count}: {result:?}"
            );
        }
        count
    }
    const SIZE: usize = if IS_SLOW { 1 << 6 } else { 1 << 9 };
    let mut notes = [common::all(SIZE), common::deep(SIZE)].concat();
    notes.push(("one of each", ONE_OF_EACH.into()));
    notes.extend(RAW_HTML.map(|text| ("HTML", text.into())));
    notes.push(("HTML with an id", "a\n\n<div>b</div>\n\n^k".into()));
    let words = "ab cd ".repeat(30);
    notes.extend(NAMES_OF_KEYS.map(|yaml| {
        let yaml = yaml
            .replace("WORDS", words.trim_end())
            .replace("WORD", &"e".repeat(90));
        ("names of keys", format!("---\n{yaml}\n---\n"))
    }));
    for (name, _, yaml) in yaml::all(SIZE) {
        notes.push((name, format!("---\n{yaml}\n---\n")));
    }
    let mut most = 0;
    for (name, text) in &notes {
        println!("each request of {name}");
        let of_note = try_each(|| parse(text).map(|note| note.walk().count()));
        let note = parse(text).unwrap();
        let of_page = try_each(|| html::write(&note, "a.md", &Options::default(), &NoFiles));
        try_each(|| html::write(&note, "a.md", &Options::default(), &AllFiles));
        try_each(|| html::write_parts(&note, "a.md", &Options::default(), 1, &AllFiles));
        // Only two of the notes have it.
        if text.contains("^k") {
            let at = Some("^k");
            try_each(|| html::write_parts_at(&note, "a.md", &Options::default(), 1, &NoFiles, at));
        }
        let asked = html::Asked {
            at: Some(html::At::Byte(text.len() / 2)),
            has_headings: true,
        };
        try_each(|| html::write_parts_for(&note, "a.md", &Options::default(), 1, &NoFiles, asked));
        let of_metadata = try_each(|| metadata::extract(&note, "a.md", &NoFiles));
        most = most.max(of_note + of_page + of_metadata);
    }
    assert!(most > 100, "{most}");
}

/// Finds a file for each link. Its own memory does not count and is always there.
struct AllFiles;

impl AllFiles {
    fn copy(text: &str) -> Option<String> {
        let (requests, failing) = (REQUESTS.get(), FAILING.replace(usize::MAX));
        let copy = text.to_string();
        REQUESTS.set(requests);
        FAILING.set(failing);
        Some(copy)
    }
}

impl Resolver for AllFiles {
    fn file(&self, _note: &str, link: &str) -> Option<String> {
        Self::copy(link)
    }

    fn address(&self, file: &str) -> Option<String> {
        Self::copy(file)
    }

    fn text(&self, file: &str, _: usize) -> Option<Cow<'_, str>> {
        let text = "---\na: b\n---\n# n *o*\n\n> - ![[p.png]] ^q\n>\n>   r[^1]\n\n[^1]: [s](t)\n";
        file.ends_with(".md").then_some(Cow::Borrowed(text))
    }
}

/// Everything that the parser knows, and what takes memory of its own: letters that change with their case or by
/// normalizing, numbers, names that are there twice, and things that other things need later.
const ONE_OF_EACH: &str = "\u{feff}---\ntags: [a, 'b #c']\nlink: \"[[d#e|f]]\"\n1: &g {h: 0x1F, i: 1.50}\nj: *g\nk: |\n  l\n  m\n---\n\
    # n *o* **p** ~~q~~ ==r== `s` [[t#u#v|w]] [[Bu\u{308}cher\u{a0}e\u{323}\u{302}\u{301}\u{304}\u{306}\u{309}\u{30a}]]\n\n\
    [a](Bu\u{308}cher%20%C3%A9.md 'b') ![c|30x40](d.png) ![[e.png|30]] ![[e.mp4]] ![[e.canvas]] ![[Bu\u{308}cher]] ![[f#^g]] ![[l.md]] ![[l.md#n o]] ![[l.md#^q]] [h][I] [i] ![j][i] <https://k.l> www.m.n o@p.q &copy; \\* #r\n\n\
    [i]: s 't'\n[I]: u\n\n\
    > [!\u{391}\u{3a3} \u{130}|v]- w [[x]]\n> y ^z\n\n\
    > [!note]\n> a\n\n> b\n>> c\n\n\
    99999999999999999999999. d\n    - [ ] e\n    - [x] f ^g\n\n1234567890123456. h\n\n\
    | i | j |\n|:-:|--:|\n| k | \u{5d0} |\n| l |\n\n\
    m[^N\u{3a3}] n[^N\u{3a3}] o^[p [^n\u{3c3}] ^[q]] [r *t ==[[u]]== s*](v)\n\n[^N\u{3a3}]: w\n\n    x ^y\n\n\
    $z$ $$a$$ %%b%% <b>c</b>\n\n$$\nd\n$$\n\n%%\ne\n%%\n\n```rust f\ng\n```\n\n    h\n\n***\n\n<div>\ni\n</div>\n\nj\n^k\n";

/// Attributes that are read and written anew, elements that start again, moves and end in others, and cells with directions.
const RAW_HTML: [&str; 7] = [
    "<table><tr><td>1<table><td>\u{5d0}<td>2</table>b<td>&amp; c<th></table>",
    "a <b class=\"tag c math\" STYLE='color: red; position: fixed; width: 1px' id=\"&copy;d\" data-E=\"&lt;&#x66;\" onclick=g title=\"\u{5d0}&quot;\">h\n\n\
     **i** <i>j [[k|l <u>m]] [n </b>](o)\n\n> p <code>q\n\n- r</i>\n\n<pre><code>s</code></pre>\n",
    "<iframe src=\" java&#115;cript:a &amp; b\"></iframe><iframe src=\"https://a.b/?c&amp;d\"></iframe><textarea>e &lt; <b> `f`</textarea><svg><b></svg>\n",
    "<a href=\"&#104;ttps://a.b\">c <div><div><p>d <a href=e>f</a> g</p></div></div>\n\nh </a></p><img srcset=\"i 1x, j&amp;k 2x\">\n",
    "| a | <b>c |\n|---|---|\n| <i>d | </table> [e](f) |\n\n<select><option>g<option>h</select> <marquee><b>i</marquee>j <ul><li>k<li>l\n",
    "- [ ] <select>![[a.md]]</select> ![[b.md]]\n",
    "<b style=\"c\\6flor: rgb(1 2 3) /* a */; position: fixed; font-family: 'a\\27 b'; background: u\\72l(((c)))\">d</b>\n",
];

/// Lists and mappings as keys, which are written again as the package `yaml` does it: in lines, with long texts folded,
/// and with their anchors, tags, aliases and comments. `WORDS` is long, and `WORD` too, without a space.
const NAMES_OF_KEYS: [&str; 10] = [
    "a: &a b\n? [&b c, *a, !!str d, !<tag:yaml.org,2002:int> 1, ! e, 0x1F, 1.50, null, true]\n: f",
    "a: &WORD b\n? [&c d, *WORD, &d [e, {f: *WORD}]]\n: g",
    "? [&a !t WORDS, b, !u [&c WORDS, 'WORDS', \"WORDS\"]]\n: d",
    "? {a: WORDS, &b c: !!str WORDS, WORDS: d, ? WORDS : e, ? [WORDS] : {WORDS: f}}\n: g",
    "? [\"WORD\", WORD, 'WORD', \"a\\nWORDS\", &WORD WORDS, !WORD \"WORD\"]\n: b",
    "? - a # b\n  # c\n\n  - &d\n    - e\n  - f: |\n      WORDS\n      g\n    ? >-\n      WORDS\n\n      h\n    : i\n: j",
    "? [a, # b\n  # c\n\n  {d: # e\n   f}, [g: h], -, ?: i]\n: k",
    "? &a [b, ? [c, d] : e, {[WORDS]: f, {g: h}: }, {}, []]\n: *a\n? *a\n: i",
    "a: &a {[b, c]: d}\n<<: *a\n? [*a, 'e''f', \"g\\t\\u00e9\", b\"c, \"\"]\n: h\ni: *a",
    "&a WORDS: b\n!!str c: d\n? !t &e WORDS\n: f\n? !u [WORDS]\n? *a\n: g",
];

/// Each step says that there is no memory, however little there is. Otherwise the program would abort,
/// and this test with it.
fn without_memory() {
    const PARTS: usize = if IS_SLOW { 8 } else { 16 };
    const SIZE: usize = if IS_SLOW { 1 << 11 } else { 1 << 13 };
    fn try_all<T>(name: &str, make: impl Fn() -> Result<T, Refusal>) {
        let before = USED.get();
        PEAK_USED.set(before);
        drop(make().unwrap());
        let needed = PEAK_USED.get() - before;
        let mut refused = 0;
        for part in 0..PARTS {
            LIMIT.set(before + needed * part / PARTS);
            let result = make().map(drop);
            LIMIT.set(usize::MAX);
            assert!(matches!(result, Ok(()) | Err(Refusal::OutOfMemory)));
            refused += usize::from(result.is_err());
            assert_eq!(USED.get(), before);
        }
        // With half of it, nothing but the last copy of a page can be left out.
        assert!(
            needed == 0 || refused >= PARTS / 2,
            "{name}: {refused} for {needed}"
        );
    }
    let mut patterns = [common::all(SIZE), common::deep(SIZE)].concat();
    // What is dropped takes no memory of its own, and this test is long.
    patterns.retain(|(name, _)| !name.starts_with("dropped"));
    patterns.push(("a long language", format!("```{}", "aB".repeat(1 << 16))));
    patterns.push(("a long name", format!("```{}", "é\\*".repeat(1 << 16))));
    let long = "e\u{301}#\u{a0}".repeat(1 << 14);
    patterns.push(("a long wikilink", format!("[[{long}|a]] [[{long}]]")));
    // Normalizing would sort them, in a list that grows without asking.
    for (name, mark) in [
        ("a letter with many accents", "\u{301}"),
        ("a letter with many vowels", "\u{f73}"),
    ] {
        patterns.push((name, format!("[[a{}]]", mark.repeat(1 << 17))));
        patterns.push((name, format!("[b](a{})", mark.repeat(1 << 17))));
    }
    for start in ["[", "![", "[b]\n\n[b", "[c]: d\n\n[c"] {
        let part = "\u{e9}%C3%A9&lt;\\*".repeat(1 << 12);
        let link = format!("{start}{part}]({part} '{part}')\n\n{start}]: {part} '{part}'");
        patterns.push(("a long link", link));
    }
    // The lists of files grow with each that is new.
    let different = (0..1 << 12).map(|it| format!("[[{it:x}]]")).collect();
    patterns.push(("wikilinks to many files", different));
    for (name, _, yaml) in yaml::all(SIZE) {
        patterns.push((name, format!("---\n{yaml}\n---\n")));
    }
    for (name, text) in &patterns {
        try_all(name, || parse(text));
        let note = parse(text).unwrap();
        try_all(name, || {
            html::write(&note, "a.md", &Options::default(), &NoFiles)
        });
        let metadata = || metadata::extract(&note, "a.md", &NoFiles);
        if metadata().map(drop) != Err(Refusal::TooMuchMetadata) {
            try_all(name, metadata);
        }
    }
}

/// A value takes 32 bytes, and 8 in what it is in, in lists that grow by a copy. The shortest take two bytes. A
/// link has four texts of its own, and there is one for each 10 bytes at most. However short the note is, the
/// names of keys that are no texts can have 1 MiB in all, and links 8, because each has the names of all keys around it.
fn properties() {
    const SIZE: usize = if IS_SLOW { 1 << 14 } else { 1 << 18 };
    for (name, _, yaml) in yaml::all(SIZE) {
        let source = format!("---\n{yaml}\n---\n");
        let note = parse(&source).unwrap();
        let before = USED.get();
        PEAK_USED.set(before);
        let metadata = metadata::extract(&note, "a.md", &NoFiles).unwrap();
        let (kept, peak) = (USED.get() - before, PEAK_USED.get() - before);
        drop(metadata);
        let more = if name.contains("key") { 10 << 20 } else { 0 };
        let is_bounded = peak <= 64 * source.len() + more;
        let [kept, peak] = [kept, peak].map(|it| it as f64 / source.len() as f64);
        println!("YAML: {name:<36} keeps {kept:5.1} and takes {peak:5.1} for each byte");
        assert!(is_bounded, "{name} takes {peak}");
    }
    // Whatever it is, by the budgets.
    for part in ["b,", "[],", "'[[b]]',", "{a},", "\"\\n\",", "&a b,"] {
        let source = format!("---\na: [{}]\n---\n", part.repeat((12 << 20) / part.len()));
        let note = parse(&source).unwrap();
        let before = USED.get();
        PEAK_USED.set(before);
        metadata::extract(&note, "a.md", &NoFiles).unwrap();
        let peak = PEAK_USED.get() - before;
        println!("12 MiB of {part} take {} MiB", peak >> 20);
        assert!(peak <= 256 << 20, "{part} takes {peak}");
    }
}

/// The paths twice, once in lower case, and 40 bytes for each file.
fn files() {
    type Path = fn(usize) -> String;
    let shapes: [(&str, Path); 2] = [
        ("different names", |it| {
            format!("notes/{}/Note {it}.md", it % 1000)
        }),
        ("one name", |it| format!("notes/{it}/index.md")),
    ];
    for (name, path) in shapes {
        for count in [5_000, 50_000] {
            let paths: Vec<_> = (0..count).map(path).collect();
            let text: usize = paths.iter().map(String::len).sum();
            let before = USED.get();
            PEAK_USED.set(before);
            let files = Files::new(paths.iter().map(String::as_str));
            let (kept, peak) = (USED.get() - before, PEAK_USED.get() - before);
            println!(
                "{count} files, {name}: {} KiB of paths, keeps {} KiB and takes {} KiB",
                text >> 10,
                kept >> 10,
                peak >> 10
            );
            assert!(kept <= 2 * text + 40 * count + 1024, "{kept}");
            assert!(peak <= 4 * kept, "{peak}");
            drop(files);
        }
    }
}

/// A page may have 128 MiB. It grows by a copy, so for a moment there can be nearly two of it.
fn embedded_notes() {
    struct Notes(String);
    impl Resolver for Notes {
        fn file(&self, _: &str, _: &str) -> Option<String> {
            Some("b.md".into())
        }
        fn text(&self, _: &str, _: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(&self.0))
        }
    }
    const COUNT: usize = if IS_SLOW { 20_000 } else { 1_000_000 };
    let mut most = 0;
    // Most nodes, sections, items, ids and footnotes for their length.
    for many in [
        "\\*",
        "#\n",
        "-\n",
        "-\n\n^a\n\n",
        "- a ^b\n",
        "^[]",
        "a\n\n",
        "~~~\n~~~\n",
        "<a>",
        "<b><p>",
    ] {
        for name in ["", "#x", "#^b"] {
            // Five are open at once.
            let text = format!("![[b{name}]]\n\n{}", many.repeat(COUNT));
            for text in [text, many.repeat(COUNT)] {
                let vault = Notes(text);
                let note = parse("![[b]]\n![[b#x]]\n![[b#^b]]").unwrap();
                let before = USED.get();
                PEAK_USED.set(before);
                let page = html::write(&note, "a.md", &Options::default(), &vault).unwrap();
                let peak = PEAK_USED.get() - before;
                assert!(page.contains("</span></p>"));
                drop(page);
                PEAK_USED.set(before);
                let page = html::write_parts(&note, "a.md", &Options::default(), 1, &vault);
                assert!(page.is_ok_and(|page| page.parts.len() > 1));
                let peak = peak.max(PEAK_USED.get() - before);
                if peak > most {
                    println!("{many:?} with {name:?}: {} MiB", peak >> 20);
                    most = peak;
                }
            }
        }
    }
    assert!(most <= 300 << 20, "{most}");
}

/// Of some notes the page has little of what was written for it at first, before their HTML was read: a `<select>` has no elements in it, and
/// embeds in coloured code are only the text of their link. Both have to be there for a moment, so what such a note may take goes by that
/// draft, and not by what is left. It is the page of the same note with an element that throws nothing away.
fn drafts() {
    const EMBED: &str = "![[a]]";
    let class = |bytes: usize| "b ".repeat(bytes / 4);
    // The note, the same without that element, and the most bytes of the draft for each byte of the note.
    type Pattern<'a> = (&'a str, &'a dyn Fn(usize) -> [String; 2], f64);
    let patterns: [Pattern; 2] = [
        (
            "embeds in code with a long class",
            &|bytes| {
                let embeds = EMBED.repeat(bytes / 2 / EMBED.len());
                ["language-a", "a"]
                    .map(|name| format!("<code class=\"{}{name}\">{embeds}", class(bytes)))
            },
            11.5,
        ),
        (
            "embeds in a select",
            &|bytes| {
                let embeds = EMBED.repeat(bytes / EMBED.len());
                ["select", "b"].map(|name| format!("<{name}>{embeds}"))
            },
            21.5,
        ),
    ];
    let take = |text: &str| {
        let note = parse(text).unwrap();
        let before = USED.get();
        PEAK_USED.set(before);
        let page = html::write(&note, "a.md", &Options::default(), &NoFiles).unwrap();
        (page.len(), PEAK_USED.get() - before)
    };
    for (name, texts, most) in patterns {
        let mut last = None;
        for bytes in [1 << 14, 1 << 15, 1 << 16] {
            let [text, plain] = texts(bytes);
            let ((page, peak), (draft, _)) = (take(&text), take(&plain));
            println!("{name}, {bytes}: takes {peak}, page {page}, draft {draft}");
            assert!(
                page < draft / 2,
                "{name} throws nothing away: {page} of {draft}"
            );
            assert!(draft as f64 <= most * text.len() as f64, "{name}: {draft}");
            assert!(
                peak <= 6 * draft + 2 * text.len() + 1024,
                "{name} takes {peak}"
            );
            // Twice as much for twice the note.
            if let Some(last) = last.replace(peak) {
                assert!(
                    peak as f64 <= 2.1 * last as f64,
                    "{name}: {peak} after {last}"
                );
            }
        }
    }
}

fn pages() {
    const SIZE: usize = if IS_SLOW { 1 << 14 } else { 1 << 18 };
    let take = |text: &str| {
        let note = parse(text).unwrap();
        let before = USED.get();
        PEAK_USED.set(before);
        let page = html::write(&note, "a.md", &Options::default(), &NoFiles).map(|page| page.len());
        let peak = PEAK_USED.get() - before;
        PEAK_USED.set(before);
        let is_refused = metadata::extract(&note, "a.md", &NoFiles).map(drop);
        assert!(matches!(is_refused, Ok(()) | Err(Refusal::TooMuchMetadata)));
        let metadata = PEAK_USED.get() - before;
        assert_eq!(USED.get(), before);
        (page, peak, metadata as f64 / text.len() as f64)
    };
    let mut longest = 0.0_f64;
    // Each has an entry of its own in the lists of files.
    let different: String = (0..SIZE / 9).map(|it| format!("[[{it:x}]]")).collect();
    let mut patterns = common::all(SIZE);
    patterns.push(("wikilinks to many files", different));
    // What is dropped is only text.
    patterns.retain(|(name, _)| !name.starts_with("dropped"));
    // This one is in `drafts`.
    patterns.retain(|(name, _)| *name != "embeds in code with a long class");
    for (name, text) in patterns {
        let (page, peak, metadata) = take(&text);
        let page = page.unwrap();
        let ratio = page as f64 / text.len() as f64;
        println!("{name:<30} page {ratio:5.2} for each byte, metadata {metadata:5.2}");
        // With HTML of the note the page is written twice, and the second can be shorter.
        let most = if text.contains('<') {
            6 * page.max(text.len()) + 2 * text.len()
        } else {
            3 * page + 2 * text.len()
        };
        assert!(peak <= most + 1024, "{name} takes {peak}");
        // An empty footnote of three bytes is in two lists. The links of any note may have 8 MiB.
        let most = 56.0_f64.max(8.0 * f64::from(1 << 20) / text.len() as f64 + 9.0);
        assert!(metadata <= most, "{name} takes {metadata} for its metadata");
        longest = longest.max(ratio);
    }
    // Empty footnotes.
    assert!(longest <= 150.0, "{longest}");
    let (page, peak, _) = take(&"\ta\n~~~\n~~~\n".repeat(200_000));
    assert_eq!(page, Err(Refusal::TooMuchHtml));
    assert!(peak <= 256 << 20, "{peak}");
    // Each row gets all columns. A direction takes 4 bytes, in a list that grows by a copy.
    let head = format!("{}\n{}\n", "a|".repeat(200_000), "-|".repeat(200_000));
    let (page, peak, _) = take(&(head + &"a|\n".repeat(200_000)));
    assert_eq!(page, Err(Refusal::TooMuchHtml));
    assert!(peak <= 260 << 20, "{peak}");
    // Two pages, the second of which can grow by a copy.
    let (page, peak, _) = take(&"<b>a\n~~~\n~~~\n".repeat(150_000));
    println!("a page with HTML takes {} MiB, {page:?}", peak >> 20);
    assert!(peak <= 330 << 20, "{peak}");
}
