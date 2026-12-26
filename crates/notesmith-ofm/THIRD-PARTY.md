# Third-party notices of `notesmith-ofm`

Parts of this crate are based on the packages below. They were ported to Rust and changed. The
rules for this are in ADR 0027 of the Notesmith repository.

## remark-parse 8.0.3

- Source: <https://github.com/remarkjs/remark>, tag `remark-parse@8.0.3`, commit
  `daddcb463af2d5b2115496c395d0571c0ff87d15`
- npm package: SHA-256 `b3530824f18b809e69c4205dceb8a6a239675e2660b7ff8ddd398f2fa2f31b96`
- Taken: which lines are blank (`lib/tokenize/blank-line.js`), which lines a paragraph has
  (`lib/tokenize/paragraph.js`), what ends a line (`lib/parse.js`), code (`lib/tokenize/` with
  `code-indented.js`, `code-fenced.js` and `code-inline.js`), escapes (`lib/tokenize/escape.js`),
  headings (`heading-atx.js` and `heading-setext.js` there), lines across the page
  (`thematic-break.js`), quotes and lists (`blockquote.js`, `list.js`, and `lib/util/` with
  `get-indentation.js` and `remove-indentation.js`), what interrupts them (`lib/parser.js`), raw HTML
  (`html-block.js` and `html-inline.js` in `lib/tokenize/`, `lib/util/html.js`, `lib/block-elements.js`),
  addresses in `<…>` (`lib/tokenize/auto-link.js`), and those without (`url.js` and `email.js` there and in
  `lib/locate/`), emphasis, strong and strikethrough (`emphasis.js`,
  `strong.js` and `delete.js` there), breaks of two spaces (`break.js`), and links, images, references and
  definitions (`link.js`, `reference.js` and `definition.js` there, `lib/util/normalize.js`), and tables
  (`table.js` there)

The npm package has no licence file. This is the file `license` of the commit.

```text
(The MIT License)

Copyright (c) 2014-2016 Titus Wormer <tituswormer@gmail.com>
Copyright (c) 2011-2014, Christopher Jeffrey (https://github.com/chjj/)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## markdown-escapes 1.0.4

- Source: <https://www.npmjs.com/package/markdown-escapes/v/1.0.4>
- npm package: SHA-256 `3a91bbda208095bafc270830eba095f3e53429a8f4f9b85022ed134d9f43a087`
- Taken: which characters a backslash can escape (`index.js`)

This is its file `license`.

```text
(The MIT License)

Copyright (c) 2016 Titus Wormer <tituswormer@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## parse-entities 2.0.0

- Source: <https://www.npmjs.com/package/parse-entities/v/2.0.0>
- npm package: SHA-256 `d6b984d3533227f1a79384c51dd3da1e9a439f1fb69a3c173e1ef8fe95cff15f`
- Taken: where an entity ends and what it stands for (`index.js`)

This is its file `license`.

```text
(The MIT License)

Copyright (c) 2015 Titus Wormer <mailto:tituswormer@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## character-entities 1.2.4, character-entities-legacy 1.1.4, character-reference-invalid 1.1.4

- Source: <https://www.npmjs.com/package/character-entities/v/1.2.4>,
  <https://www.npmjs.com/package/character-entities-legacy/v/1.1.4>,
  <https://www.npmjs.com/package/character-reference-invalid/v/1.1.4>
- npm packages: SHA-256 `3d00ecbd0e5ee404524f87eba877c280a4a1f75cc91fc6b10e6a5ed624799d21`,
  `c499354876217da41eb2b853b2fff68dbb6e6b39881043cc16dacc3847cac75a` and
  `a8634df7c57d19a2282b20d3672079e329d74f88598605fed573354ef18b61c4`
- Taken: all of their data (`index.json` of each), but for 97 names that HTML does not have, and the
  characters of four others, which are from the HTML Standard. The names of the first two are in `src/entities.rs`, which
  `tools/ofm-entities/run.sh` in the Notesmith repository generates from the packages. The numbers of the
  third are in `src/entity.rs`, written by hand

By their readmes, the packages have the data from the HTML Standard, <https://html.spec.whatwg.org>.

All three have this file `license`.

```text
(The MIT License)

Copyright (c) 2015 Titus Wormer <tituswormer@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## collapse-white-space 1.0.6

- Source: <https://www.npmjs.com/package/collapse-white-space/v/1.0.6>
- npm package: SHA-256 `b8437ea5b6c9d29eb2d91c647f0ed6f1cbfe9a6378e8aa77e4d784ecc91b58b9`
- Taken: white space in the name of a definition counts as one space (`index.js`)

This is its file `license`.

```text
(The MIT License)

Copyright (c) 2015 Titus Wormer <tituswormer@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## trim 0.0.1

- Source: <https://www.npmjs.com/package/trim/v/0.0.1>
- npm package: SHA-256 `1ba51464620dddb322062585b02f3f0ad12b82f5acef319c158fce0c99339cb6`
- Taken: that white space is JavaScript's `\s`, where a paragraph ends (`index.js`)

This is the licence in its `Readme.md`.

```text
(The MIT License)

Copyright (c) 2012 TJ Holowaychuk <tj@vision-media.ca>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## trim-trailing-lines 1.1.4

- Source: <https://www.npmjs.com/package/trim-trailing-lines/v/1.1.4>
- npm package: SHA-256 `6095d5ca5736a1b0a943e295c0a782ecdde21a918562ddbcec2e9cc63f8d6aa0`
- Taken: that indented code ends before its empty lines (`index.js`)

This is its file `license`.

```text
(The MIT License)

Copyright (c) 2015 Titus Wormer <mailto:tituswormer@gmail.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

## Lucide, the icons

- Source: <https://github.com/lucide-icons/lucide>, `icons/copy.svg`, and those of callouts: `alert-triangle`, `bug`,
  `check`, `check-circle-2`, `chevron-down`, `clipboard-list`, `flame`, `help-circle`, `info`, `list`, `pencil`, `quote`, `x` and `zap`. Some have
  another name there now. Of embeds: `file` and `layout-dashboard`.
- Taken: the shapes of the icon in the button that copies code (`src/html.rs`), of those of the kinds of callouts (`src/callout.rs`), of the arrow
  that folds them, and of files without a picture (`src/html/embed.rs`). They are here only because the page that Obsidian makes has them, and ours is the same. They come from captures of that page.

```text
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
```

Lucide began as a copy of Feather, <https://github.com/feathericons/feather>, and says that portions
of it are from there. Its list of such icons does not name `copy`, but Feather has an icon of this
name, and Lucide's file goes back to it. Feather also has some of those of callouts, such as `info` and `zap`. So this is Feather's licence.

```text
The MIT License (MIT)

Copyright (c) 2013-2023 Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## yaml 2.9.1

- Source: <https://github.com/eemeli/yaml>, npm package <https://www.npmjs.com/package/yaml/v/2.9.1>
- Taken: nothing. Its source was not read. `src/yaml.rs` gives the same results where no capture of Obsidian says otherwise, which
  `tools/ofm-compare` checks by running the package.

This is its file `LICENSE`.

```text
Copyright Eemeli Aro <eemeli@gmail.com>

Permission to use, copy, modify, and/or distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright notice
and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS
OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE.
```
