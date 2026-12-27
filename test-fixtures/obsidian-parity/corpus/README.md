# The corpus

Short notes that each show one thing, to compare Notesmith with Obsidian on. What Obsidian
makes of them is in `../captures`. How the comparison works is in
[`crates/notesmith-parity/README.md`](../../../crates/notesmith-parity/README.md).

## Names

`<set>/<feature>/<case>.md`, for example `handwritten/callouts/malformed-no-bang.md`. This is
the id of the case, and never changes. The first folder is the set, the second the feature. There
is no other metadata, and none of it is in the note, where Obsidian would see it.

- In `commonmark` and `gfm`, the feature is the section of the specification, without
  "(extension)". The case is the start of the SHA-256 of the note. The examples have numbers, too,
  but those change with every version.
- In `handwritten`, the case starts with its kind: `minimal`, `boundary`, `malformed` or
  `unicode`. Every feature has all four.
- In `interactions`, the folder is where something stands and the case starts with what stands there:
  `in-tables/tag--….md` has a tag in a table. [Below](#interactions) is which pairs there are.
- In `links`, a folder is one question about links (`link-…`) or embeds (`embed-…`).
- In `fuzz`, the case is the start of the SHA-256 of the note, too. The feature is where the first difference
  from Obsidian was when the note was found: what the judge calls that place on the page, or the field of the
  metadata.
- `shared` is not a feature. It holds the notes and other files that cases link to, in folders of
  its own if need be. They are captured but are no cases.
- Neither is a note with the name of its feature folder, `<feature>/<feature>.md`. It is there for
  the cases beside it, because Obsidian looks in the folder of the note first. `notesmith-parity`
  lists these at `accept` and `check`, so that a case with such a name does not go unnoticed.

Some names promise something else than the note shows. They stay, because an id never changes:

- `frontmatter/malformed-json` has JSON as its frontmatter, which is valid YAML, and Obsidian
  reads it.
- `tags/malformed-lone-hash` is an empty heading to Obsidian.
- `tabs/boundary-mixed-list-six-deep` has no tab. Its lists are indented with spaces.
- `raw-html/boundary-image-data-url` is a Markdown image, not HTML.

```
cargo run -p notesmith-parity -- report --only callouts
```

## Sets, sources and licences

| Set | Source | Licence |
|---|---|---|
| `commonmark` | the examples in the [CommonMark specification 0.31.2](https://spec.commonmark.org/0.31.2/), © 2014-16 John MacFarlane ([spec.txt](https://github.com/commonmark/commonmark-spec/blob/0.31.2/spec.txt)) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| `gfm` | those examples in the [GitHub Flavored Markdown specification 0.29](https://github.github.com/gfm/) that are not in `commonmark`, by GitHub, based on the one by John MacFarlane ([spec.txt](https://github.com/github/cmark-gfm/blob/0.29.0.gfm.13/test/spec.txt)) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| `handwritten` | written for this project | that of this repository |
| `interactions`, `links` | written for this project. The pictures, sounds, videos and PDFs were made with a script, from drawn shapes, a tone and test patterns, and have no metadata but the names of the encoders | that of this repository |
| `fuzz` | found by [`tools/obsidian-fuzz`](../../../tools/obsidian-fuzz/README.md), which writes notes at random and changes those of `handwritten`, `interactions` and `links`, and then shortens them. What is in `shared` was written for this project, the picture, the tone, the film and the PDF by a script | that of this repository |

**Changes to the specifications**: every example is a file of its own, `→` is a tab, and the
expected HTML is left out. Obsidian's answers in `../captures/commonmark` and `../captures/gfm`
are made from the examples and are under the same licence, CC BY-SA 4.0.

**What else is in the captures**: `../captures` has the pages and metadata that Obsidian 1.16.2 made
of the notes. They are here only to test how compatible Notesmith is. Beside the text of the notes,
the pages have parts by others, which keep their own terms:

- the markup that Obsidian puts around the notes, for example of callouts, of its PDF viewer and of a base
- the markup of MathJax for formulas, and the diagrams that Mermaid drew
- icons of [Lucide](https://github.com/lucide-icons/lucide), some of which come from Feather. Their class
  is `lucide-` and the name: `alert-triangle`, `arrow-down`, `arrow-up`, `arrow-up-down`, `bug`, `check`,
  `check-circle-2`, `chevron-down`, `chevrons-up-down`, `clipboard-list`, `copy`, `file`, `flame`,
  `help-circle`, `info`, `layout-dashboard`, `layout-list`, `list`, `list-filter`, `more-vertical`, `pencil`,
  `plus`, `quote`, `search`, `settings`, `sliders-horizontal`, `stretch-horizontal`, `table`,
  `text-align-start`, `x`, `zap`, `zoom-in` and `zoom-out`. All have the shapes of `lucide-static` 1.15.0. The buttons that zoom a diagram have no
  such class, but the shapes of `minus`, `plus` and `rotate-ccw`. The licences of Lucide and Feather are
  in [the notices of the app](../../../ui/app/static/THIRD-PARTY.txt).

The pages in [`crates/notesmith-parity/tests/pdf`](../../../crates/notesmith-parity/tests/pdf) are
of the same kind. They have Obsidian's PDF viewer and the icon `lock`, too.

The other vaults in `../vaults.txt` are fixtures from before the corpus:

| Vault | Source | Licence |
|---|---|---|
| `golden-vault`, `test-fixtures/malformed-vault`, `test-fixtures/obsidian-sandbox`, `test-fixtures/obsidian-export-vault` | written for this project, as far as its history tells | that of this repository |

**The notes of the last two** were replaced twice, both times on 2026-12-23 (#309):

1. Until then they were copies of the notes in the folder `Sandbox` of
   [obsidianmd/obsidian-help](https://github.com/obsidianmd/obsidian-help), for which no licence was
   found. An agent put notes about an invented rowing club in their place. A review found that most of
   those in `Formatting/` still followed the originals line by line, in other words.
2. A second agent then wrote all of them again, about an invented repair workshop. It was told not to
   open the originals, the notes from the first time, their captures or Obsidian's help before its
   drafts were committed, and says that it did not. It worked from the file names, the tests, which
   quoted three phrases of the first agent's notes, and a list of the elements, classes, attributes
   and metadata keys in the captures. It is a language model, so it may have met Obsidian's
   public help in training.

`Formatting/` still has one note for each kind of formatting, under the file names of the originals,
and is the same in both vaults. So is the one note there that embeds the others, `Format your notes`.
The names of the other notes are new, except `test-ofm/Welcome.md`. There are no images: the addresses
in the notes lead to `example.com`.

Scripts then compared the notes with those they replaced, and with the English pages and the `Sandbox`
of obsidian-help as of its commit `1264c89a48d3`. No run of four words is shared with either
beyond everyday phrases, most of which were reworded. In the order of headings, lists, tables, quotes and paragraphs, none
follows its predecessor. All other text in the repository was compared with obsidian-help before, in
runs of eight words. What is left in common there is the address of that repository, above, and a
well-known example of a Mermaid diagram in `tools/obsidian-capture/test_e2e.py`.

## Limits

- Obsidian captured every note here, so none is listed as rejected.
- There is no raw HTML with the class `mermaid` yet. The capture tool rejected a page with one
  when these captures were made.
- `large-inputs` stays far below what makes Obsidian give up. Every launch reads the whole vault,
  so one note that takes Obsidian seconds would slow down the capture of all the others.
- The captures of `commonmark` and `gfm` were made with the capture tool as of `c271dab`, those of
  `golden-vault`, `obsidian-sandbox` and `obsidian-export-vault` as of `0605d5f`, those of
  `interactions`, `malformed-vault` and the held-back cases as of `3fd820b`, and those of `handwritten`
  and `links` as of `f4c07eb`. So `tool_sha256` in `capture.json` differs. The second can also capture raw HTML with the class
  `mermaid`. The third can also capture more PDFs, and notes that git cannot carry. With it, the score of the older
  held-back cases stayed the same. The last can also pause, and captured the older notes of `handwritten` as before.
- **How deep things nest** is in `large-inputs/boundary-nested-…`. Obsidian does not index a note with
  10,000 quotes or 1,000 lists in one another, so these are not here. In the page of 1,000
  quotes, those from the 512th on are beside each other, because Chrome puts no element deeper. The
  judge refuses such pages from a candidate, so `boundary-nested-quotes-1000` passes only with one
  that does the same.
  The same goes for callouts, which take two elements each, and three if they nest in titles:
  `large-inputs/boundary-nested-callouts-300` and `…-callout-titles-300` are past it.
- **How deep lists and mappings nest in properties** is in `large-inputs/…-size-…`, with 300 levels, and
  1,000 for lists, which lose all properties. In between Obsidian has no fixed limit. The same note
  kept its properties or lost them by what else was in the vault, so do not add a case there.
- The emphases in `large-inputs/boundary-nested-emphases-…` nest for CommonMark, but not for Obsidian:
  the next `*` closes the first, so the page is one or two levels deep. They show no limit for inline
  nesting, and are here because they are hard for other parsers. What does nest is one kind of marker
  in another, all of them in `emphasis/boundary-all-kinds-in-one-another`, and links in links after a
  `</a>`. In `large-inputs/boundary-nested-links-1000` the metadata has all 1,000. Its page does not
  show the nesting, because each `</a>` closes the link around it.
- **Inline footnotes in one another**: Obsidian does not index a note with 3,000 of them, and with 1,000
  only when the machine is not busy, so `large-inputs/boundary-nested-inline-footnotes-300` has 300.
  Its page shows only the first two, and its metadata has only the first. Left open they are plain text
  and cost Obsidian little, so `large-inputs/malformed-open-inline-footnotes` has 3,000. The note
  `deeply-nested-footnotes` of `test-fixtures/malformed-vault` has both.
- **Active content** in `raw-html` is harmless: the capture has no network, addresses are at
  `example.com` or lead nowhere, and a script would at most set an attribute or a title, or show a
  message. The captures show what Obsidian leaves in the page, not what would be loaded or run.
- A note of 5.4 MB in one line is not here because of its size. Obsidian finds a wikilink and a tag in
  the middle of it.
- Obsidian does not run the search of a `query` block in a capture, so its page only has the source.
- **Not in `links`**: a name that is in two folders whose paths are equally long, and two names in one
  folder that differ only in NFC and NFD, because Obsidian has no stable answer; two names in one
  folder that differ only in case, because macOS and Windows cannot hold them; an embedded `.canvas`
  and a base with invalid YAML, because Obsidian fails on them.
- A base without a filter lists the whole vault, so its page would change with every new case, and
  could name one. The one in `links/shared` lists a folder of `shared`.
- What a link to a heading or block finds is not in the metadata, which only has the note, and does
  not show in the HTML of the link. It shows where the same target is embedded, so `embed-sections`
  and `embed-blocks` ask for the same things as `link-headings`, `link-nested-headings` and
  `link-blocks`.
- The captures of `embed-pdf` have all of the markup of Obsidian's PDF viewer. The judge leaves out the
  inside of the viewer and the height it writes on the embed, see section 6 of
  [ADR 0026](../../../docs/adr/0026-obsidian-parity-gate.md).

## Interactions

Not every feature with every other one. `tools/obsidian-parity/pairs.py` prints a table of which
features are shown in which contexts, and for every pair that is left out, why. Its `check`, which
is also one of the tests, says whether there is a case here for each pair of the table, and none for
any other.

Most of the notes were made by the same script, by putting a snippet, such as a link with a shown
text, into a template, such as the last cell of a table. Where that gives nonsense, or the
interesting place is the seam of two blocks, the note was written by hand. The snippets and
templates are not in the repository. A pair has one or more cases, drawn at random, and what a case
shows is only in its name. So neither the table nor the names here have gaps that tell what is held
back.

## Links

**What a link resolves to** is in the captures as `resolvedLinks` and `unresolvedLinks`: for each
note the paths, or the texts of links that lead nowhere, and how many links there are to each. Both
are cases, `metadata/resolvedLinks` and `metadata/unresolvedLinks`. They do not say which link leads
where, so nearly every note in `links` has only one link.

**The vault** is `links/shared`: notes and files with the same name at different depths, names that
differ in case or accents, names with all kinds of characters, notes with many headings and block
ids, media, and embeds that go round in circles.

**Series are not complete.** Where cases come in series, such as the ways to write one name, some
were left out on purpose when the set was made. So a gap in a series is no sign of a held-back case.

**No case links to another case.** One of the two could be held back, and a link here to a note that
is missing would tell of it. Cases link to `shared`, to `<feature>/<feature>.md`, to themselves, or
to notes that exist nowhere. `split` refuses links to the cases of this split and of all before, also
in link definitions, `obsidian:` addresses, made notes, canvases and bases. `shared` is the same
on both sides, so a held-back case finds there what it would find here. No file in `shared` is only
for held-back cases, see the rule below. The rule does not look at single headings and block ids, so
there are some that no case at all asks for.

`split` does not catch a base that selects by folder. In a held-back capture it would list the hidden
cases of that folder, and which ones are missing here would show in the one that is visible. A `query`
block would do the same if Obsidian ran it in a capture. Let them select from `shared` only.

**NFC and NFD.** Names in decomposed letters are in `links/.made-notes.json` instead of being files,
because git on macOS cannot carry them, and so is one with a no-break space. The capture tool makes
the notes for Obsidian, see
[its README](../../../tools/obsidian-capture/README.md#notes-that-git-cannot-carry). No two files in
one folder have names that macOS or Windows take for the same.

## Adding cases

**One or a few**: put a note into the folder of its feature, or make a new folder. Then:

```
tools/obsidian-parity/corpus.py check
tools/obsidian-parity/refresh.sh test-fixtures/obsidian-parity/corpus/handwritten
cargo run -p notesmith-parity -- accept
tools/obsidian-parity/corpus.py check
```

These are all visible, and take no part in any choice of what is held back. That is right for a
gap that somebody noticed and for a bug, because whoever works on the parser knows of it anyway.
If the first `corpus.py check` says `not OK` and did not before the new notes, a name is taken by a
held-back case. Take other names for all the new notes at once. Do not try them one by one, because
that would tell which name it is. A name cannot be changed after the capture without a new one, so
check before it. The check at the end is for what was held back in the meantime.

Notes are compared as bytes, and `.gitattributes` keeps git from changing line endings. Keep
each vault to a few hundred notes, because Obsidian reads all of it at every launch.

**Many at once**, or a new set: hold back a part. Write them to a folder outside the repository, as
`<set>/<feature>/<case>.md`, with what they link to in `<set>/shared`. If they were made from
something that would name them all, put that in the folder `sources`. It goes to the held-back cases
and nowhere else. Then run

```
tools/obsidian-parity/corpus.py split FOLDER      # moves them, and says only how many
tools/obsidian-parity/corpus.py capture           # the ones that are held back
tools/obsidian-parity/corpus.py check             # OK, or not OK
```

and commit `../held-back.sha256`, which the first two renew. If `capture` says that notes were
rejected, try again when the machine is less busy. `capture` is also needed after an
update of Obsidian or of the capture tool. A feature with fewer than five new cases in the folder
stays visible as a whole, so collect them for one `split` rather than running it for each.

A new set also needs a line in `../vaults.txt`. For a new version of a specification, change its
address and hash in `corpus.py`, and run `corpus.py specs FOLDER` before `split`. Cases that are
there already stay where they are.

## Held-back cases

About a fifth of each set. The first three were chosen before anything was captured. The others had
been captured before, to leave out what Obsidian rejects, but the key is older and knows nothing of
that:

| Set | Here | Held back |
|---|---|---|
| `commonmark` | 522 | 130 |
| `gfm` | 31 | 10 |
| `handwritten` | 523 | 133 |
| `interactions` | 296 | 73 |
| `links` | 284 | 72 |

Since then, 35 cases, then 121, 85, 127, 133, 195, 538, 221 and 23 more were added to `handwritten`,
and 41, then 131 to `links`, without a split. `fuzz` has never had one: what a search finds is there
to be fixed. It has 103 from the first round, with seed 323.

The held-back cases are in `$XDG_DATA_HOME/notesmith-parity-held-back`, usually
`~/.local/share/notesmith-parity-held-back`, or wherever `NOTESMITH_PARITY_HELD_BACK` says. Beside
it is at most the version before the last change. **Back it up**, because the handwritten ones cannot
be made again.

```
cargo run -p notesmith-parity -- held-back
```

prints the score, and nothing else about them. It fails if the folder is missing, and if anything
in it is not as it was when `../held-back.sha256` was written.

**The rule.** `corpus.py split` sorts the new cases of each feature in each set by the HMAC-SHA256
of their id. If there are at least five, it holds back the first fifth, rounded, but never the last
case of a kind, the last one of a pair of features, or the last one in the set that names a certain
shared file. So whatever is in `shared` and in the table of pairs is also asked for here, or by no
case at all. A case that has to stay is skipped, and the next one is taken. The first split, of the
cases in the table, held back from two cases on, and knew only kinds. The key is random,
was made once before anything was captured, and is in the folder. So is `batches.json`, with the
cases of each split and what each of them must not be the last of. `corpus.py check` makes the choice again from both and compares.

**Recovery.** `split` and `capture` never change the folder in place. They make the next version
beside it, as `….partial` and once it is complete as `….new`, then renew `../held-back.sha256`, then
swap, and keep the old version as `….previous`. The score and `check` use whichever of the last three
the hash is of. That is why both also work on another branch, one version behind.

All checkouts and branches share the folder, but each has its own hash. So if the two do not fit,
the folder is usually fine and the checkout is old. **Delete nothing, and copy the folder and
everything beside it before you change any of it.** None of these steps needs a look at the cases.

- *Interrupted*: run the same command again. It finishes the swap, or starts over. For `split`,
  first write the same notes to the folder again if they are gone.
- *"… is complete, but not what … says"*: there is a finished `….new`, of another checkout, which
  has yet to swap it in, or of a run here that stopped right before it renewed the hash. Look for
  its hash as below. If a branch has it, change the cases there, or merge it first. Only if none has,
  and it was a run here, rename `….new` and run the command again.
- *"newer than this checkout"*: the hash here is that of `….previous`. Look for the newer one as below.
- *"not those of this checkout"*: the hash here fits none of them. This checkout may be two or more
  versions behind, so look for a newer hash as below, before anything else.

**To look for the hash** of the folder, or of `….new`, go through the other checkouts, also for
changes that are not committed, and all branches:

```
git worktree list
git fetch --all
git log --all --format='%h %ad %D' -p -- test-fixtures/obsidian-parity/held-back.sha256
```

Each version has its own hash in the hidden file `.seal` to compare with, except those from before
`corpus.py` wrote one.
Then update the branch, or merge the one that has it.

*If no checkout or branch has it*, the change to `held-back.sha256` was thrown away before it was
committed. Copy `.seal` from the folder over `held-back.sha256`. If `corpus.py check` then says OK,
the folder has the cases that were chosen, so commit the hash. After a `split`, first run it again
with the same notes, which brings back those that belong here.

*Only if the folder itself is damaged*, so that `.seal` does not lead to an OK, put back a copy, and
one that is not older than the newest hash of any branch: `check` in a checkout of that branch says
OK for it. An older copy lacks the cases that were held back since. Keep the damaged folder, too. Do
not write a new hash for a folder that you cannot explain.

A version that is about to go but has cases that the next one lacks is kept as `….kept-<hash>`.
Hidden files, such as those a file manager leaves, do not count.

**What this is good for.** If the score here rises and the one there does not, the parser has been
fitted to the cases it was shown. Nothing in the repository names what is held back, and no
command does: names have no numbers that could have gaps, the choice cannot be repeated without
the key, and the hash covers the key, so that it does not confirm a guess.

**What it does not do.**

- It keeps nothing secret from whoever looks. The folder can be read by every process of its
  owner. An agent that works on the parser has to be told not to, and better cannot.
- The examples of the specifications are public. Whoever compares a specification with the
  corpus knows which ones are missing. The loop is only not shown them.
- Parsers are developed with these examples, and models have read them. A good score on them is
  no proof of anything new.
- The handwritten ones were written together with the rest, by one author, an agent, which knows
  them all. It did not see which were held back, but it, its log and whoever reads that must not
  work on the parser. And cases by one author are alike, so these find less than notes by others
  would.
- The fixtures from before the corpus were public already, so none of them is held back.
- A score that is looked at often enough can be fitted to, too, if slowly.
