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
- `shared` is not a feature. It holds notes for others to link to.

```
cargo run -p notesmith-parity -- report --only callouts
```

## Sets, sources and licences

| Set | Source | Licence |
|---|---|---|
| `commonmark` | the examples in the [CommonMark specification 0.31.2](https://spec.commonmark.org/0.31.2/), © 2014-16 John MacFarlane ([spec.txt](https://github.com/commonmark/commonmark-spec/blob/0.31.2/spec.txt)) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| `gfm` | those examples in the [GitHub Flavored Markdown specification 0.29](https://github.github.com/gfm/) that are not in `commonmark`, by GitHub, based on the one by John MacFarlane ([spec.txt](https://github.com/github/cmark-gfm/blob/0.29.0.gfm.13/test/spec.txt)) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| `handwritten` | written for this project | that of this repository |

**Changes to the specifications**: every example is a file of its own, `→` is a tab, and the
expected HTML is left out. Obsidian's answers in `../captures/commonmark` and `../captures/gfm`
are made from the examples and are under the same licence, CC BY-SA 4.0.

The other vaults in `../vaults.txt` are fixtures from before the corpus:

| Vault | Source | Licence |
|---|---|---|
| `golden-vault`, `test-fixtures/malformed-vault` | written for this project, as far as its history tells | that of this repository |
| `test-fixtures/obsidian-sandbox` | the folder `Sandbox` of [obsidianmd/obsidian-help](https://github.com/obsidianmd/obsidian-help) | **none found** |
| `test-fixtures/obsidian-export-vault` | the same for `Formatting/`. `test-ofm/Welcome.md` looks like the note that Obsidian puts into a new vault | **none found** |

The last two were compared with commit `1264c89a48d3` of obsidian-help on 2026-12-23. Of the 31
notes in `obsidian-sandbox`, 28 are the same byte for byte, and `Start here.md`,
`Formatting/Callout.md` and `Formatting/Links.md` differ in a few lines. The 21 notes in
`obsidian-export-vault/Formatting` are the same as in `obsidian-sandbox`. That repository has no
licence file, GitHub's API reports no licence, and neither its README nor its English pages grant
one. So its help pages are not in the corpus. Whether the two fixtures may stay is for the
maintainer to decide, and with them `test-fixtures/obsidian-golden`, `golden-html` in the export
vault and the captures, which are made from the same text.

## Limits

- Obsidian captured every note here, so none is listed as rejected.
- There is no raw HTML with the class `mermaid`: the capture tool rejects a page with one,
  because it cannot tell where it is from.
- `large-inputs` stays far below what makes Obsidian give up. Every launch reads the whole vault,
  so one note that takes Obsidian seconds would slow down the capture of all the others.
- The captures of the three sets were made with the capture tool as of `c271dab`. Later versions
  save the same, but `tool_sha256` in `capture.json` differs.
- How features work together, links between notes and embeds are not covered yet
  ([#314](https://github.com/surdy/notes-method/issues/314)).

## Adding cases

Put a note into the folder of its feature, or make a new folder. Then:

```
tools/obsidian-parity/refresh.sh test-fixtures/obsidian-parity/corpus/handwritten
cargo run -p notesmith-parity -- accept
```

Notes are compared as bytes, and `.gitattributes` keeps git from changing line endings. Keep
each vault to a few hundred notes, because Obsidian reads all of it at every launch.

**To hold back a part of many new cases**, write them to a folder outside the repository, as
`<set>/<feature>/<case>.md`, and run

```
tools/obsidian-parity/corpus.py split FOLDER      # moves them, and says only how many
tools/obsidian-parity/corpus.py capture           # the ones that are held back
```

and commit `../held-back.sha256`, which both of them renew. The second is also needed after an
update of Obsidian or of the capture tool.

A new set also needs a line in `../vaults.txt`. For a new version of a specification, change its
address and hash in `corpus.py`, and run `corpus.py specs FOLDER` before `split`. Cases that are
there already stay where they are.

## Held-back cases

About a fifth of the three sets, chosen before anything was captured:

| Set | Here | Held back |
|---|---|---|
| `commonmark` | 522 | 130 |
| `gfm` | 31 | 10 |
| `handwritten` | 523 | 133 |

The held-back cases are in `$XDG_DATA_HOME/notesmith-parity-held-back`, usually
`~/.local/share/notesmith-parity-held-back`, or wherever `NOTESMITH_PARITY_HELD_BACK` says. **There
is no other copy. Back it up**, because the handwritten ones cannot be made again.

```
cargo run -p notesmith-parity -- held-back
```

prints the score, and nothing else about them. It fails if the folder is missing, and if anything
in it is not as it was when `../held-back.sha256` was written.

**The rule.** `corpus.py split` sorts the new cases of each feature in each set by the HMAC-SHA256
of their id. It holds back the first fifth, rounded, and at least one. It leaves the last case of
each kind, and the only case of a feature. The key is random, was made once before anything was
captured, and is in the folder. With it the choice can be made again from the same cases.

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
