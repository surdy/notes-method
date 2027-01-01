# Where links lead

`cases.json` says for some small vaults to which note a link leads. The index (`notesmith-index`) and the app (`wikilink-resolver.ts`) have
to give the same answers, and both read this file in their tests.

`notes` are paths, and titles that differ from the name of the file. Each of `links` is the note that has the link, what stands in it before a `#`,
and the note that it leads to, or `null`. `files` are paths of files that are no notes: a link that leads to one of them leads to no note. By file names the rules are those of Obsidian, see `resolver.rs` in `notesmith-ofm`, which is
checked with what Obsidian says. Titles are an addition of Notesmith, see `docs/obsidian-differences.md`.
