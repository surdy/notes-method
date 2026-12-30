//! What `syntax::extract` finds, and how that differs from the regular expressions that `parse_note` had for tasks before #325, and
//! for fields before #326. Every difference on
//! the notes of the repository and on random ones must have one of the reasons in this file.

use notesmith_core::{InlineField, Note, StatusGroup, TaskStatusMap, VaultName, VaultPath};
use notesmith_ofm::{Document, Kind, NodeId, parse};
use notesmith_vault::index_changes::{self, before};
use notesmith_vault::syntax::{Extracted, PlacedTask, extract, mark_of};
use notesmith_vault::task_changes::{self, tasks_before};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;

fn new(text: &str) -> Extracted {
    extract(&parse(text).unwrap(), &TaskStatusMap::default())
}

/// The line, the character in the box, the text, its fields, and the task around it.
fn tasks(text: &str) -> Vec<String> {
    let found = new(text).tasks;
    let show = |it: &PlacedTask| {
        let fields: BTreeMap<_, _> = it.task.inline_fields.iter().collect();
        let fields: String = fields
            .iter()
            .map(|(key, value)| format!(" {key}={value}"))
            .collect();
        let parent = it.parent.map(|it| format!(" in {it}")).unwrap_or_default();
        let (line, mark) = (it.task.position.line, &text[it.mark.clone()]);
        format!("{line}[{mark}]{}{fields}{parent}", it.task.content)
    };
    found.iter().map(show).collect()
}

fn fields(text: &str) -> Vec<String> {
    let found = new(text).inline_fields;
    let show = |it: &InlineField| {
        let at = it.position;
        assert!(text[at.offset..].starts_with('['));
        assert!(text[..at.offset + at.length].ends_with(']'));
        format!("{}:{} {}={}", at.line, at.column, it.key, it.value)
    };
    found.iter().map(show).collect()
}

#[test]
fn tasks_and_where_they_are() {
    // As the old parser has them.
    assert_eq!(
        tasks("- [ ] a\n    - [x] b  [due:: 2026-01-02] c\n- [/] d 📅 2025-03-15 🔼 #e ^f"),
        [
            "1[ ]a",
            "2[x]b c due=2026-01-02 in 0",
            "3[/]d 📅 2025-03-15 🔼 #e ^f"
        ]
    );
    // Only a task is one above, however far out it is.
    assert_eq!(
        tasks("- [ ] a\n    - b\n        - [ ] c\n\n- d\n    - [ ] e\n"),
        ["1[ ]a", "3[ ]c in 0", "6[ ]e"]
    );
    // An item can go on to the start of the next one.
    assert_eq!(tasks("- [ ] a\n\n- [ ] b\n"), ["1[ ]a", "3[ ]b"]);
    // Those that the old one does not see.
    assert_eq!(
        tasks(
            "* [ ] a\n\n+ [ ] b\n\n1. [ ] c\n\n> - [ ] d\n\n> [!n] - [ ] e\n> - [ ] f\n\n-   [ ] g\n\n- [ ]\th\n\n[^1]: - [ ] i"
        ),
        [
            "1[ ]a", "3[ ]b", "5[ ]c", "7[ ]d", "9[ ]e", "10[ ]f", "12[ ]g", "14[ ]h", "16[ ]i"
        ]
    );
    assert_eq!(
        tasks("- [ ] run `a [b:: c]` [d:: `e`]"),
        ["1[ ]run `a [b:: c]` d=`e`"]
    );
    // Two on a line have their own text, and their own place in the file.
    let two = "\u{feff}---\na: b\n---\n- [ ] - [x] é [c:: d]\n";
    assert_eq!(tasks(two), ["4[ ]", "4[x]é c=d in 0"]);
    let marks: Vec<_> = new(two).tasks.into_iter().map(|it| it.mark).collect();
    assert_eq!(marks, [19..20, 25..26]);
    // Each line ending ends a line, and is not in the hash.
    let hashes = |text: &str| -> Vec<_> {
        let tasks = new(text).tasks.into_iter();
        tasks.map(|it| it.task.content_hash.unwrap()).collect()
    };
    let line = "  - [ ] a [b:: c]";
    let hash = blake3::hash(line.as_bytes()).to_hex().to_string();
    let lines = format!("{line}\r\n{line}\r{line}\n");
    assert_eq!(hashes(&lines), [hash.clone(), hash.clone(), hash]);
}

/// The old one takes these for tasks. What Obsidian does counts here.
#[test]
fn what_is_no_task() {
    for none in [
        "%%\n- [ ] a\n%%",
        "<div>\n- [ ] a\n</div>",
        "$$\n- [ ] a\n$$",
        "```\n- [ ] a\n```",
        "a\n\n    - [ ] b",
        "a\n    - [ ] b",
        "- [\u{1f389}] a",
        "\u{a0}- [ ] a",
        "\u{a0}- [ ] a\n---\n",
        "\u{b}- [ ] a\n---\n",
        "\u{c}- [ ] a\n---\n",
        "---\n- [ ] a\n---",
    ] {
        assert!(tasks(none).is_empty(), "{none:?}");
    }
}

/// The settings say what a character means. An unknown one is open, and a capital letter is as the small one, if it is not there itself.
#[test]
fn statuses_come_from_the_settings() {
    let groups = |statuses: &TaskStatusMap| -> Vec<_> {
        let note = parse("- [ ] a\n- [x] b\n- [X] c\n- [-] d\n- [!] e\n- [\u{e9}] f").unwrap();
        let tasks = extract(&note, statuses).tasks.into_iter();
        tasks.map(|it| it.task.status_group).collect()
    };
    use StatusGroup::{Done, Open};
    let mut statuses = TaskStatusMap::default();
    assert_eq!(groups(&statuses), [Open, Done, Done, Done, Open, Open]);
    let done = statuses.statuses[&'x'].clone();
    let open = statuses.statuses[&' '].clone();
    statuses.statuses.insert('!', done.clone());
    statuses.statuses.insert('\u{e9}', done);
    statuses.statuses.insert('X', open);
    assert_eq!(groups(&statuses), [Open, Done, Open, Done, Done, Done]);
}

#[test]
fn a_task_is_found_again_at_its_place() {
    let text = "---\na: b\n---\n> 1. [ ] c\n> 2. [ ] d\n\n- [ ] - [ ] e\n- [ ] f\n- [ ] f\n";
    let found = new(text).tasks;
    assert_eq!(found.len(), 6);
    let again = |text: &str, task: &PlacedTask| {
        let hash = task.task.content_hash.as_deref().unwrap();
        mark_of(&parse(text).unwrap(), task.mark.start, hash, task.alike)
    };
    for task in &found {
        assert_eq!(again(text, task), Some(task.mark.clone()));
        // It is as good after a change below, also of the same line's length.
        assert_eq!(
            again(&format!("{text}- [ ] g"), task),
            Some(task.mark.clone())
        );
        // Nothing is there if something came before it, or its line is another one.
        assert_eq!(again(&format!("a\n\n{text}"), task), None);
        let mut other = text.to_string();
        other.replace_range(task.mark.clone(), "x");
        assert_eq!(again(&other, task), None);
    }
    // In a comment it is no task, though its line and its place are the same.
    let task = &new("aa\n- [ ] b").tasks[0];
    assert_eq!(again("aa\n- [ ] b", task), Some(6..7));
    assert_eq!(again("%%\n- [ ] b", task), None);
    // The same line, but not the place of a box in it.
    let hash = found[0].task.content_hash.as_deref().unwrap();
    assert_eq!(
        mark_of(&parse(text).unwrap(), found[0].mark.start + 1, hash, 1),
        None
    );
    assert_eq!(mark_of(&parse(text).unwrap(), usize::MAX, hash, 1), None);
}

/// With lines that have the same text, the place and the hash can be those of another task.
#[test]
fn a_task_is_not_taken_for_another_one_like_it() {
    let again = |text: &str, task: &PlacedTask| {
        let hash = task.task.content_hash.as_deref().unwrap();
        mark_of(&parse(text).unwrap(), task.mark.start, hash, task.alike)
    };
    let two = new("- [ ] a\n- [ ] a\n").tasks;
    assert_eq!([two[0].alike, two[1].alike], [2, 2]);
    // The first is gone, and the second at its place.
    assert_eq!(again("- [ ] a\n", &two[0]), None);
    // One was added above, below, or both.
    let three = "- [ ] a\n- [ ] a\n- [ ] a\n";
    assert_eq!([again(three, &two[0]), again(three, &two[1])], [None, None]);
    // One below or above is gone, or is another one now, or is no task any more.
    assert_eq!(again("- [ ] a\nb", &two[0]), None);
    assert_eq!(again("bbbbbbb\n- [ ] a\n", &two[1]), None);
    assert_eq!(again("- [ ] a\n- [x] a\n", &two[0]), None);
    assert_eq!(again("- [ ] a\n%%\n- [ ] a\n", &two[0]), None);
    // Others are of no matter, and neither is one in a comment.
    for other in ["- [ ] b", "- [x] a", "- [ ] a ", "\n%%\n- [ ] a\n%%"] {
        let text = format!("- [ ] a\n- [ ] a\n{other}");
        for task in &two {
            assert_eq!(again(&text, task), Some(task.mark.clone()), "{other:?}");
        }
    }
    // Each task on a line counts, and those of all such lines.
    let line = "- [ ] - [ ] a\n";
    let four = new(&line.repeat(2)).tasks;
    assert_eq!(four.iter().map(|it| it.alike).collect::<Vec<_>>(), [4; 4]);
    for task in &four {
        assert_eq!(again(&line.repeat(2), task), Some(task.mark.clone()));
        assert_eq!(again(line, task), None);
    }
    // What cannot be told apart: the first was moved behind the second.
    assert_eq!(again("- [ ] a\n- [ ] a\n", &two[0]), Some(3..4));
    // Nor this: the first box of a line is gone, and there is a new one at its end. What was the second is now at the first place.
    let line = "- [ ] - [ ] - [ ] \n";
    let first = &new(line).tasks[0];
    let changed = line.replacen("- [ ] ", "", 1).replace('\n', "- [ ] \n");
    assert_eq!(again(&changed, first), Some(3..4));
}

#[test]
fn inline_fields() {
    assert_eq!(
        fields("é [a:: b] [c:: [[d]], [[e]]]\n# [f::]\n- [ ] [g:: h] [g:: i]"),
        [
            "1:3 a=b",
            "1:11 c=[[d]], [[e]]",
            "2:3 f=",
            "3:7 g=h",
            "3:15 g=i"
        ]
    );
    // In a task, the last one with a key counts.
    assert_eq!(tasks("- [ ] [g:: h] [g:: i]"), ["1[ ] g=i"]);
    // What nobody sees can have some, and so can HTML.
    assert_eq!(
        fields("%%[a:: b]%%\n\n<div>[c:: d]</div>\n<!-- [e:: f] -->"),
        ["1:3 a=b", "3:6 c=d", "4:6 e=f"]
    );
    // A block of HTML is one piece of text, with the attributes of its tags.
    assert_eq!(fields("<div title=\"[a:: b]\">c</div>"), ["1:13 a=b"]);
    assert!(fields("c <i title=\"[a:: b]\">d</i>").is_empty());
    let hidden = "- [ ] a <!-- [b:: c] --> <i title=\"[d:: e]\">";
    assert_eq!(fields(hidden), ["1:14 b=c"]);
    assert_eq!(tasks(hidden), ["1[ ]a <!-- --> <i title=\"[d:: e]\"> b=c"]);
    assert_eq!(
        fields("a <!--[b:: c]\n[d:: e]--> f"),
        ["1:7 b=c", "2:1 d=e"]
    );
    // Two side by side are no link with a label, and `!` can end a sentence.
    assert_eq!(
        fields("[a:: b][c:: d] e![f:: g]"),
        ["1:1 a=b", "1:8 c=d", "1:18 f=g"]
    );
    assert_eq!(fields("[a:: b] c\n[d:: `e`]"), ["1:1 a=b", "2:1 d=`e`"]);
    assert_eq!(fields("[a:: [b:: c] d]"), ["1:1 a=[b:: c"]);
    // There can be one in the text of a link.
    assert_eq!(fields("[c [a:: b]](d)"), ["1:4 a=b"]);
    // A `[` that is of something else.
    for none in [
        "[[a:: b]]",
        "![[a:: b]]",
        "\\[a:: b]",
        "\\[[[a:: b]]",
        "<http://c/[a::b]>",
        "[c](d[a::b])",
        "[a:: b]: c",
        "[a:: b](c)",
        "![a:: b](c)",
        "^[a:: b]",
        "`[a:: b]`",
        "$[a:: b]$",
        "$$\n[a:: b]\n$$",
        "```\n[a:: b]\n```",
        "    [a:: b]",
        "---\nc: [a:: b]\n---",
        "c <b title=\"[a:: b]\">",
        "[c](d \"[a:: b]\")",
        "[^a::b]\n\n[^a::b]: c",
        "[:: b]",
        "[a: b]",
        "[a:: b",
    ] {
        assert!(fields(none).is_empty(), "{none:?} {:?}", fields(none));
    }
    // With a definition, a reference is a link or an image.
    for text in ["[a:: b]", "![a:: b]", "[c][a:: b]"] {
        assert_eq!(fields(text).len(), 1);
        assert_eq!(fields(&format!("{text}\n\n[a:: b]: d")).len(), 0, "{text}");
    }
}

/// Why the new one has something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    /// Obsidian has another marker, more space, or a quote or a footnote around it.
    OtherTasks,
    /// The old one leaves out all lines that touch what it takes for code, also `code` in their text.
    TouchesCode,
    /// A line with several, of which the old one sees the first, or none.
    SeveralInALine,
    /// Only here does a CR alone end a line, as in Obsidian.
    LoneCr,
    /// Obsidian has code, HTML, a comment, maths or properties there.
    NoList,
    /// It is so far in that it goes on with the text above.
    TextAbove,
    /// Something else than spaces and tabs is before the `-`, such as a no-break space or a form feed. For the old one it is white
    /// space, and for Obsidian it is text, so the line is a paragraph, or a heading with `---` below it.
    OtherSpace,
    /// Obsidian does not take an emoji for a status.
    Emoji,
    /// Here lines are counted in the file.
    LineNumber,
    /// The bracket is that of code, maths, a link or something else that is no text.
    OtherBracket,
    /// Another field begins before it, or ends behind where it begins.
    OtherFieldAround,
    /// The fields in the text of a task are others, for one of the reasons above.
    TextOfTask,
}

struct Both<'t> {
    text: &'t str,
    tree: Document<'t>,
    old: Note,
    new: Extracted,
    /// Where the places of the old one count from.
    body: usize,
}

impl<'t> Both<'t> {
    fn new(text: &'t str) -> Self {
        let tree = parse(text).unwrap();
        let mut old =
            notesmith_vault::parse_note(&VaultName::new("v"), &VaultPath::new("a.md"), text);
        let new = extract(&tree, &TaskStatusMap::default());
        // It does not even look for the tree of some notes, and must not miss one.
        let marks: Vec<_> = old.tasks.iter().map(|it| it.mark).collect();
        let expected: Vec<_> = new.tasks.iter().map(|it| it.mark.start).collect();
        assert_eq!(marks, expected, "{text:?}");
        old.tasks = tasks_before(&old.body, &TaskStatusMap::default());
        assert_eq!(old.inline_fields, new.inline_fields, "{text:?}");
        old.inline_fields = before::parse_inline_fields(&old.body);
        let body = text.len() - old.body.len();
        Self {
            text,
            tree,
            old,
            new,
            body,
        }
    }

    /// As the old one has it, which only knows LF.
    fn line(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |it| it + 1);
        let end = self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |it| at + it);
        start..end
    }

    fn has_lone_cr(&self, at: usize) -> bool {
        self.text[self.line(at)]
            .trim_end_matches('\r')
            .contains('\r')
    }

    /// From the outermost node with this byte to the innermost.
    fn around(&self, byte: usize) -> Vec<NodeId> {
        let mut around = Vec::new();
        let mut at = Some(self.tree.root());
        while let Some(id) = at {
            around.push(id);
            let has = |id: &NodeId| self.tree.span(*id).contains(&byte);
            at = self.tree.children(id).find(has);
        }
        around
    }

    fn kinds(&self, byte: usize) -> Vec<Kind> {
        let around = self.around(byte).into_iter();
        around.map(|id| self.tree.kind(id)).collect()
    }

    /// The text behind the box without these fields of the note, and what they are. So a task has all those of its line.
    fn without_fields(
        &self,
        from: usize,
        fields: &[InlineField],
    ) -> (String, HashMap<String, String>) {
        let line = self.line(from);
        let mut text = String::new();
        let mut at = from;
        let mut found = HashMap::new();
        for it in fields
            .iter()
            .filter(|it| it.position.offset >= from && it.position.offset < line.end)
        {
            text += &self.text[at..it.position.offset];
            text += " ";
            at = it.position.offset + it.position.length;
            found.insert(it.key.clone(), it.value.clone());
        }
        text += &self.text[at..line.end];
        (text.split_whitespace().collect::<Vec<_>>().join(" "), found)
    }

    fn differences(&self) -> Result<BTreeSet<Why>, String> {
        let mut found = BTreeSet::new();
        self.fields(&mut found)?;
        self.tasks(&mut found)?;
        self.has_reasons_for_the_user()?;
        Ok(found)
    }

    /// `task_changes` finds the same, and knows a reason for each.
    fn has_reasons_for_the_user(&self) -> Result<(), String> {
        let found = task_changes::compare(self.text, &TaskStatusMap::default());
        assert_eq!(
            [found.before, found.now],
            [self.old.tasks.len(), self.new.tasks.len()]
        );
        let count = |wanted: fn(&task_changes::Change) -> bool| {
            let changes = found.changes.iter();
            changes.filter(|it| wanted(it)).count()
        };
        let (new, gone) = (count(|it| !it.was), count(|it| !it.is));
        assert_eq!(found.before + new, found.now + gone);
        let unknown = found
            .changes
            .iter()
            .find(|it| it.why == task_changes::Why::Unknown);
        unknown.map_or(Ok(()), |it| Err(format!("no reason: {it:?}")))?;

        let found = index_changes::compare(self.text);
        for what in [
            index_changes::What::Link,
            index_changes::What::Embed,
            index_changes::What::MarkdownLink,
            index_changes::What::ExternalLink,
            index_changes::What::Tag,
            index_changes::What::Field,
        ] {
            let of_it = found.changes.iter().filter(|it| it.what == what);
            let (mut new, mut gone) = (0, 0);
            for change in of_it {
                new += usize::from(!change.was);
                gone += usize::from(!change.is);
                if change.why == index_changes::Why::NotKnown {
                    return Err(format!("no reason: {change:?}"));
                }
            }
            let count = |counts: &BTreeMap<_, usize>| counts.get(&what).copied().unwrap_or(0);
            // One that is of another kind now is in both.
            let is_other = found.changes.iter().any(|it| it.was && it.is);
            if !is_other && count(&found.before) + new != count(&found.now) + gone {
                return Err(format!("{what:?} do not add up: {found:?}"));
            }
        }
        Ok(())
    }

    fn tasks(&self, found: &mut BTreeSet<Why>) -> Result<(), String> {
        let mut new: BTreeMap<usize, Vec<&PlacedTask>> = BTreeMap::new();
        for task in &self.new.tasks {
            assert!(self.text[..task.mark.start].ends_with('['));
            assert!(self.text[task.mark.end..].starts_with(']'));
            new.entry(self.line(task.mark.start).start)
                .or_default()
                .push(task);
        }
        for old in &self.old.tasks {
            let start = self.body + old.position.offset;
            let line = &self.text[self.line(start)];
            let Some(same) = new.remove(&start) else {
                let why = self.why_no_task(start, line);
                found.insert(why.ok_or_else(|| format!("only old: {line:?}"))?);
                continue;
            };
            if same.len() > 1 || self.has_lone_cr(start) {
                found.insert(if same.len() > 1 {
                    Why::SeveralInALine
                } else {
                    Why::LoneCr
                });
                continue;
            }
            // A comment can end in the middle of a line, and then the list is behind it.
            if self.text[start..same[0].mark.start].trim_start() != "- [" {
                found.insert(Why::NoList);
                continue;
            }
            let it = &same[0].task;
            if it.position.line != old.position.line {
                let has_cr = self.text[..start].replace("\r\n", "").contains('\r');
                assert!(self.body > 0 || has_cr);
                found.insert(if has_cr { Why::LoneCr } else { Why::LineNumber });
            }
            let place = [it.position.offset, it.position.length, it.position.column];
            assert_eq!(place, [start, old.position.length, old.position.column]);
            assert_eq!(it.content_hash, old.content_hash);
            assert_eq!(
                (it.status_char, it.status_group),
                (old.status_char, old.status_group)
            );
            let expected = self.without_fields(same[0].mark.end + 1, &self.new.inline_fields);
            assert_eq!((&it.content, &it.inline_fields), (&expected.0, &expected.1));
            if (&it.content, &it.inline_fields) != (&old.content, &old.inline_fields) {
                let is_in = |at: usize| self.line(start).contains(&at);
                let of = |fields: &[InlineField], from: usize| -> Vec<_> {
                    let fields = fields
                        .iter()
                        .map(|it| (from + it.position.offset, it.key.clone(), it.value.clone()));
                    fields.filter(|it| is_in(it.0)).collect()
                };
                let differ =
                    of(&self.old.inline_fields, self.body) != of(&self.new.inline_fields, 0);
                // In a task the old one looks at each `[`, also at those that are no field of the note.
                if !(differ || line.contains("![") || line.contains("[[")) {
                    return Err(format!("text: {line:?} {it:?}"));
                }
                found.insert(Why::TextOfTask);
            }
        }
        for (start, tasks) in new {
            let line = &self.text[self.line(start)];
            let why = self.why_new_task(start, line, tasks.len());
            found.insert(why.ok_or_else(|| format!("only new: {line:?}"))?);
        }
        Ok(())
    }

    fn why_no_task(&self, start: usize, line: &str) -> Option<Why> {
        let marker = start + line.find("- [")?;
        let kinds = self.kinds(marker);
        let is_other = |it: &Kind| {
            matches!(
                it,
                Kind::Frontmatter
                    | Kind::IndentedCode
                    | Kind::FencedCode
                    | Kind::CodeSpan
                    | Kind::Html
                    | Kind::InlineHtml
                    | Kind::Comment
                    | Kind::Math { .. }
                    | Kind::MathBlock
            )
        };
        if self.has_lone_cr(start) {
            Some(Why::LoneCr)
        } else if kinds.iter().any(is_other) {
            Some(Why::NoList)
        } else if self.text[start..marker].contains(|it| !matches!(it, ' ' | '\t')) {
            Some(Why::OtherSpace)
        } else if self.text[marker + 3..].chars().next()?.len_utf16() > 1 {
            Some(Why::Emoji)
        } else if kinds.contains(&Kind::Paragraph) && marker > start {
            Some(Why::TextAbove)
        } else {
            None
        }
    }

    fn why_new_task(&self, start: usize, line: &str, count: usize) -> Option<Why> {
        let is_old_one = line.trim_start().strip_prefix("- [").is_some_and(|it| {
            let mut rest = it.chars();
            rest.next();
            rest.as_str().starts_with("] ")
        });
        if self.has_lone_cr(start) {
            Some(Why::LoneCr)
        } else if !is_old_one || start < self.body {
            Some(if count > 1 {
                Why::SeveralInALine
            } else {
                Why::OtherTasks
            })
        } else if self.text[..self.line(start).end].contains(['`', '~']) {
            Some(Why::TouchesCode)
        } else {
            None
        }
    }

    fn fields(&self, found: &mut BTreeSet<Why>) -> Result<(), String> {
        type Found = BTreeMap<usize, (usize, String, String)>;
        let list = |fields: &[InlineField], from: usize| -> Found {
            let field = |it: &InlineField| {
                (
                    from + it.position.offset,
                    (it.position.length, it.key.clone(), it.value.clone()),
                )
            };
            fields.iter().map(field).collect()
        };
        let old = list(&self.old.inline_fields, self.body);
        let new = list(&self.new.inline_fields, 0);
        let is_around = |fields: &Found, at: usize| {
            let before = fields.range(..at).next_back();
            before.is_some_and(|(start, (length, ..))| start + length > at)
        };
        for (at, field) in &old {
            if new.get(at) == Some(field) {
                continue;
            }
            let why = if self.has_lone_cr(*at) {
                Why::LoneCr
            } else if self.has_other_bracket(*at) {
                Why::OtherBracket
            } else if is_around(&new, *at) {
                Why::OtherFieldAround
            } else {
                return Err(format!("field only old: {field:?} {:?}", self.kinds(*at)));
            };
            found.insert(why);
        }
        for (at, field) in &new {
            if old.get(at) == Some(field) {
                continue;
            }
            let why = if self.has_lone_cr(*at) {
                Why::LoneCr
            } else if is_around(&old, *at) {
                Why::OtherFieldAround
            } else if self.text[..*at].ends_with('!') {
                Why::OtherBracket
            } else if self.text[..*at].contains(['`', '~']) {
                Why::TouchesCode
            } else if *at < self.body {
                Why::OtherTasks
            } else {
                return Err(format!("field only new: {field:?}"));
            };
            found.insert(why);
        }
        Ok(())
    }

    /// Whether this `[` is in something that has no text, or is itself a sign of what it is in. A comment has text.
    fn has_other_bracket(&self, at: usize) -> bool {
        let around = self.around(at);
        let has_no_text = |id: &NodeId| match self.tree.kind(*id) {
            Kind::InlineHtml => !self.tree.source(*id).starts_with("<!--"),
            kind => matches!(
                kind,
                Kind::Frontmatter
                    | Kind::IndentedCode
                    | Kind::FencedCode
                    | Kind::CodeSpan
                    | Kind::Math { .. }
                    | Kind::MathBlock
                    | Kind::Wikilink
                    | Kind::Embed
                    | Kind::Escape
                    | Kind::Address
                    | Kind::Definition
                    | Kind::Destination
                    | Kind::Title
            ),
        };
        // If it is in the text of one, there is a node for that.
        let innermost = around.last().map(|id| self.tree.kind(*id));
        let is_sign = matches!(
            innermost,
            Some(
                Kind::Link
                    | Kind::Reference
                    | Kind::Image
                    | Kind::ImageReference
                    | Kind::Label
                    | Kind::InlineFootnote
                    | Kind::FootnoteReference
                    | Kind::FootnoteDefinition
            )
        );
        is_sign || around.iter().any(has_no_text)
    }
}

fn notes(folder: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            notes(&path, found);
        } else if path.extension().is_some_and(|it| it == "md") {
            // Some are not UTF-8, and no note then.
            found.extend(std::fs::read_to_string(&path));
        }
    }
}

#[test]
fn differences_on_the_notes_of_the_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut all = Vec::new();
    for folder in ["test-fixtures", "golden-vault", "kits", "docs"] {
        notes(&root.join(folder), &mut all);
    }
    let mut tasks = 0;
    for text in all.iter().filter(|text| parse(text).is_ok()) {
        let both = Both::new(text);
        tasks += both.old.tasks.len();
        if let Err(what) = both.differences() {
            panic!("{what}\n{text}");
        }
    }
    assert!(tasks > 200, "{tasks}");
}

#[test]
fn differences_on_random_notes() {
    const PIECES: [&str; 71] = [
        "---\na: b\n---\n",
        "\u{a0}",
        "\u{c}",
        "\u{b}- [ ] ",
        "<!-- [h:: i] -->",
        "<b c=\"[h:: i]\">",
        "- [ ] ",
        "- [x] ",
        "- [ ] ",
        "- [X] ",
        "- [\u{1f389}] ",
        "- [!] ",
        "* [ ] ",
        "1. [ ] ",
        "- ",
        "\n",
        "\n",
        "\n",
        "\n",
        "\n\n",
        "    ",
        "  ",
        "\t",
        "> ",
        "[a:: b]",
        "[due:: 2026-01-02]",
        "[c:: [[d]]]",
        "[e:: `f`]",
        "[a:: ",
        "]",
        "[",
        "![",
        "[[g:: h]]",
        "\\",
        "`",
        "```",
        "~~~",
        "$",
        "$$",
        "%%",
        "<b>",
        "<!--",
        "-->",
        "<div>",
        "[^1]",
        "[^1]: ",
        "word",
        "word ",
        " ",
        "](u)",
        "[a:: b]: c",
        "---\n",
        "|",
        "# ",
        "> [!n] ",
        "\r",
        "[[j]]",
        "![[k#l|m]]",
        "[[n\\|o]]",
        "[[",
        "]]",
        "[p](q%20r.md)",
        "[s](https://t \"u\")",
        "![v](w.png)",
        "[x](<y z>)",
        "[",
        "#tag",
        "#\u{fc}/1",
        " #tag ",
        "(#other)",
        "^id",
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut seen = BTreeSet::new();
    for _ in 0..40_000 {
        let text: String = (0..2 + next(12))
            .map(|_| PIECES[next(PIECES.len())])
            .collect();
        match Both::new(&text).differences() {
            Ok(found) => seen.extend(found),
            Err(what) => panic!("{what}\n{text:?}"),
        }
    }
    // None of the reasons is only made up.
    assert_eq!(seen.len(), 12, "{seen:?}");
}

/// Many tasks on a line, or many fields, take no longer for each than a few do, and no text is there twice.
#[test]
fn time_and_text_grow_with_the_note() {
    let started = std::time::Instant::now();
    let line = format!("{}{}\n", "- [ ] ".repeat(190), "[a:: b] é ".repeat(20_000));
    let many = "- [ ] a [b:: c] `d` [[e::f]] \\[\n    1. [x] g\n\n".repeat(30_000);
    let open = ["[a:: [b ".repeat(100_000), "[[a::".repeat(100_000)];
    let [first, second] = open;
    for (text, count) in [(line, 190), (many, 60_000), (first, 0), (second, 0)] {
        let found = new(&text);
        assert_eq!(found.tasks.len(), count);
        let length: usize = found.tasks.iter().map(|it| it.task.content.len()).sum();
        assert!(length <= text.len());
        if let Some(task) = found.tasks.last() {
            let hash = task.task.content_hash.as_deref().unwrap();
            let again = mark_of(&parse(&text).unwrap(), task.mark.start, hash, task.alike);
            assert_eq!(again, Some(task.mark.clone()));
        }
    }
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}
