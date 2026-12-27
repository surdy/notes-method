// Compares notesmith-ofm with remark-parse 8 on random texts: the kinds and places of blocks, the
// places of inlines, and the text of everything. Then with Obsidian on the committed captures: the
// sections, and each byte of the pages, but for the colours of code. Only notes that are made of what
// the parser covers count. The others are skipped, and their number is printed.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { corrected } from './names.mjs'

// Replaces the one place that has this text.
function patch(file, from, to) {
  const [before, after, ...others] = readFileSync(file, 'utf8').split(from)
  if (after === undefined || others.length) throw new Error(`${file} is not as expected`)
  writeFileSync(file, `${before}${to}${after}`)
}
// So here remark-parse 8 is changed where Obsidian is known to differ, or where the library differs by choice.
// In parse-entities, an `&` that starts no entity repeats the one before it: `&copy; &!` becomes `© ©!`. The
// library does not do that, and neither does Obsidian, by captures that are not in the corpus yet.
const reset = "      entityCharacters = ''\n"
patch('node_modules/parse-entities/index.js', reset, `      reference = ''\n${reset}`)
// In Obsidian a line of an item that has no indentation does not keep that of the others, by
// `lists/boundary-six-spaces-after-blank-line` and `lists/boundary-plain-line-below-nested-item`.
patch(
  'node_modules/remark-parse/lib/util/remove-indentation.js',
  '      minIndent = Infinity\n\n      break\n',
  '',
)
// Obsidian reads no escape before an entity after a fence, so `\\&copy;` is none there, by a capture that is not in the
// corpus yet. That it does the same in addresses, titles and the text of images is a guess.
for (const [file, names] of Object.entries({
  'code-fenced': ['flag'],
  link: ['url', 'title', 'content'],
  definition: ['url', 'title'],
  reference: ['content'],
})) {
  for (const name of names) {
    patch(
      `node_modules/remark-parse/lib/tokenize/${file}.js`,
      `self.unescape(${name})`,
      `${name}.replace(/\\\\([\\n!-\\/:-@[-\`{-~])/g, (_, it) => '&#' + it.charCodeAt() + ';')`,
    )
  }
}
// Its references find their definitions as in later versions, by `links/unicode-link-label-in-other-case`.
patch(
  'node_modules/remark-parse/lib/util/normalize.js',
  'collapseWhiteSpace(value).toLowerCase()',
  'collapseWhiteSpace(value).toLowerCase().toUpperCase()',
)
// Nor has it the mistakes of the package in the names, by captures that are not in the corpus yet. Not loaded with `import`, which would keep them.
const list = 'node_modules/character-entities/index.json'
const json = (file) => JSON.parse(readFileSync(file, 'utf8'))
const entities = corrected(json(list), json('node_modules/character-entities-legacy/index.json'))
writeFileSync(list, JSON.stringify(entities))
console.log('remark-parse 8 is changed here in five ways, see the top of tools/ofm-compare/compare.mjs')
const { default: remark } = await import('remark-parse')
const { default: unified } = await import('unified')
const { default: decode } = await import('parse-entities')

const [program, parity, count, seed] = process.argv.slice(2)
const mark = '\ufeff'

// What the library says about each text, see examples/tree.rs.
function ask(what, texts) {
  const input = Buffer.concat(
    texts.flatMap((text) => [Buffer.from(`${Buffer.byteLength(text)}\n`), Buffer.from(text)]),
  )
  const run = spawnSync(program, [what], { input, maxBuffer: 1 << 30 })
  if (run.status !== 0) throw new Error(`${program} failed: ${run.stderr}`)
  let at = 0
  return texts.map(() => {
    const end = run.stdout.indexOf('\n', at)
    const start = end + 1
    at = start + Number(run.stdout.subarray(at, end))
    return run.stdout.subarray(start, at).toString()
  })
}

// The tree of each text, with offsets in UTF-16. Obsidian does not count the first byte order mark.
function parse(texts) {
  const trees = ask('tree', texts)
  return texts.map((text, index) => {
    const bytes = Buffer.from(text)
    const units = (offset) =>
      bytes.subarray(0, offset).toString().length - (text.startsWith(mark) ? 1 : 0)
    const root = { children: [] }
    const open = [root]
    for (const line of trees[index].split(',').filter(Boolean)) {
      const [depth, kind, start, end, definition] = line.split(' ')
      const source = bytes.subarray(+start, +end).toString()
      const node = { kind, start: units(+start), end: units(+end), source, children: [] }
      if (definition) node.definition = units(+definition)
      open[depth - 1].children.push(node)
      open[depth] = node
    }
    return root.children
  })
}

// What a node stands for.
const value = ({ kind, source, children }) =>
  kind === 'Escape' ? source.slice(1).replace(/\r\n?/g, '\n')
  : kind === 'Entity' ? decode(source)
  : ['Text', 'Tag', 'BlockId'].includes(kind) ? source.replace(/\r\n?/g, '\n')
  : children.filter((child) => child.kind !== 'Info').map(value).join('')

// A part of a link, or nothing.
const part = (node, kind) => {
  const found = node.children.find((child) => child.kind === kind)
  return found && value(found)
}

// remark-parse keeps spaces after the last word of a fence, but only if the text ends there too. We never do.
// Those of entities go too, for both.
const withoutEnd = (meta) => meta.replace(/[ \t]+$/, '')

// In remark-parse 8, a block id that is a block has the indentation that its container leaves there, and here none.
function withoutIndentation([kind, level, start, end, inlines]) {
  const id = inlines.length === 1 && /^[ \t]+(\^[-\dA-Za-z]+)$/.exec(inlines[0])?.[1]
  return id ? [kind, level, end - id.length, end, [id]] : [kind, level, start, end, inlines]
}

// The same for both: [kind, start, end, text], and inlines as text with nodes in between.
function ours(blocks) {
  return blocks.map((block) => {
    const { kind, start, end, children, source } = block
    if (kind === 'Quote') return ['quote', start, end, ours(children)]
    if (kind === 'Item') return ['item', start, end, ours(children)]
    if (kind.startsWith('List')) {
      const first = kind.includes('is_ordered:true') ? Number.parseInt(source.trimStart(), 10) : null
      return ['list', start, end, first, kind.includes('is_loose:true'), ours(children)]
    }
    if (kind === 'ThematicBreak') return ['break', start, end]
    if (kind === 'Html') return ['html', start, end, value(block)]
    if (kind === 'Table') {
      const aligned = children.map((child) => /^TableColumn\((\w+)\)$/.exec(child.kind)?.[1].toLowerCase()).filter(Boolean)
      const rows = children.filter((child) => child.kind === 'TableRow')
      return ['table', start, end, aligned, rows.map((row) => [row.start, row.end, row.children.map((cell) => ourInlines(cell.children))])]
    }
    if (kind === 'Definition') return ['definition', start, end, part(block, 'Destination'), part(block, 'Title') || '']
    if (/Code$/.test(kind)) {
      const info = children.find((child) => child.kind === 'Info')
      const [, lang, meta] = /^([ \t]?[^ \t]*)[ \t]*([^]*)$/.exec(info ? value(info) : '')
      return ['code', start, end, lang, withoutEnd(meta), value(block)]
    }
    // For remark-parse 8, a paragraph of its own.
    if (kind === 'BlockId') return ['text', 0, start, end, [source]]
    // `Heading(1)`
    const level = /\d/.exec(kind)?.[0] ?? 0
    return withoutIndentation(['text', +level, start, end, ourInlines(children)])
  })
}

function ourInlines(children) {
  const names = { Emphasis: 'emphasis', Strong: 'strong', Strikethrough: 'delete' }
  const inlines = children.map((child) =>
    child.kind === 'CodeSpan' ? ['code', child.start, child.end, value(child)]
    : child.kind === 'HardBreak' ? ['break', child.start]
    : child.kind === 'InlineHtml' ? ['html', child.start, child.end, value(child)]
    : child.kind === 'Link' ? ['link', child.start, child.end, part(child, 'Destination'), part(child, 'Title') || '', ourInlines(textOf(child))]
    : child.kind === 'Image' ? ['image', child.start, child.end, part(child, 'Destination'), part(child, 'Title') || '', part(child, 'Alt') ?? '']
    : child.kind === 'Reference' ? ['reference', child.start, child.end, child.definition ?? -1, ourInlines(textOf(child))]
    : child.kind === 'ImageReference' ? ['picture', child.start, child.end, child.definition ?? -1, part(child, 'Alt') ?? '']
    : child.kind === 'Address' ? ['address', child.start, child.end, value(child)]
    : names[child.kind] ? [names[child.kind], child.start, child.end, ourInlines(child.children)]
    : value(child),
  )
  return joined(inlines)
}

const textOf = (link) => link.children.filter(({ kind }) => !['Destination', 'Title', 'Label'].includes(kind))

function joined(inlines) {
  const result = []
  for (const inline of inlines) {
    if (typeof inline === 'string' && typeof result.at(-1) === 'string') result.push(result.pop() + inline)
    else result.push(inline)
  }
  return result
}

// Obsidian drops the first byte order mark before its parser. Wikilinks are its own, so remark-parse has
// nothing to compare them with. The captures have.
function theirs(note) {
  if (/\[\[[^\r\n]*\]\]/.test(note)) return
  // Nor maths, in which nothing else is read.
  if (/\$[^]*\$/.test(note)) return
  // Nor highlights.
  if (/==[^\s][^]*==/.test(note)) return
  // Nor frontmatter.
  if (/^\ufeff?---[\r\n]/.test(note)) return
  // Nor callouts.
  if (note.includes('[!')) return
  // Its tasks are others.
  if (/[-+*.)][ \t]+\[[^\r\n]\][ \t]/.test(note)) return
  // Nor footnotes.
  if (/\[\^|\^\[/.test(note)) return
  const text = note.startsWith(mark) ? note.slice(1) : note
  const tree = unified().use(remark, { commonmark: true }).parse(text)
  // The first definition of a name counts.
  const definitions = new Map()
  const find = (node) => {
    if (node.type === 'definition' && !definitions.has(node.identifier)) definitions.set(node.identifier, node.position.start.offset)
    node.children?.forEach(find)
  }
  find(tree)
  const blocks = theirBlocks(tree, text, definitions)
  // After another mark, it counts one too few for the first line of what is in a container.
  const isNested = blocks?.some(([kind]) => kind === 'quote' || kind === 'list')
  if (!isNested || !text.startsWith(mark)) return blocks
}

// Nothing, if one of them is not covered.
function theirBlocks(parent, text, definitions) {
  const blocks = parent.children.map((block) => {
    const place = [block.position.start.offset, block.position.end.offset]
    if (['blockquote', 'list', 'listItem'].includes(block.type)) {
      const inside = theirBlocks(block, text, definitions)
      if (!inside) return
      if (block.type === 'blockquote') return ['quote', ...place, inside]
      if (block.type === 'listItem') return ['item', ...place, inside]
      const isLoose = block.spread || block.children.some((item) => item.spread)
      return ['list', ...place, block.start, isLoose, inside]
    }
    if (block.type === 'code') return ['code', ...place, block.lang ?? '', withoutEnd(block.meta ?? ''), block.value]
    if (block.type === 'thematicBreak') return ['break', ...place]
    if (block.type === 'html') return ['html', ...place, block.value]
    if (block.type === 'definition') return ['definition', ...place, block.url, block.title ?? '']
    if (block.type === 'table') {
      // In Obsidian all lines of a table start with a `|`, or none does. Else it has another table, or none.
      const firsts = block.children.map((row) => text.slice(row.position.start.offset))
      firsts.push(text.slice(block.children[0].position.end.offset).replace(/^[ \t]*(\r\n?|\n)[> \t]*/, ''))
      if (new Set(firsts.map((line) => /^[ \t]*\|/.test(line))).size > 1) return
      // And other white space at the start of a line is nothing.
      if (firsts.some((line) => /^[ \t]*[^\S \t\r\n]/.test(line))) return
      const rows = block.children.map((row) => [
        row.position.start.offset, row.position.end.offset, row.children.map((cell) => theirInlines(cell, text, definitions)),
      ])
      if (rows.some(([, , cells]) => cells.includes(undefined))) return
      return ['table', ...place, block.align.map((it) => it ?? 'none'), rows]
    }
    if (!['paragraph', 'heading'].includes(block.type)) return
    const inlines = theirInlines(block, text, definitions)
    if (inlines) return withoutIndentation(['text', block.depth ?? 0, ...place, inlines])
  })
  if (!blocks.includes(undefined)) return blocks
}

function theirInlines(parent, text, definitions) {
  const inlines = parent.children.map((child) => {
    const place = [child.position.start.offset, child.position.end.offset]
    if (child.type === 'text') return child.value
    if (child.type === 'inlineCode') return ['code', ...place, child.value]
    if (child.type === 'html') return ['html', ...place, child.value]
    if (child.type === 'link' && text[place[0]] !== '[') return ['address', ...place, child.children.map((it) => it.value).join('')]
    const inner = () => theirInlines(child, text, definitions)
    const definition = definitions.get(child.identifier) ?? -1
    if (child.type === 'link' && text[place[0]] === '[') return inner() && ['link', ...place, child.url, child.title ?? '', inner()]
    if (child.type === 'image') return ['image', ...place, child.url, child.title ?? '', child.alt ?? '']
    if (child.type === 'linkReference') return inner() && ['reference', ...place, definition, inner()]
    if (child.type === 'imageReference') return ['picture', ...place, definition, child.alt ?? '']
    // It ends behind what a container takes off the next line, where ours ends with its line ending.
    if (child.type === 'break') return ['break', place[0]]
    if (!['emphasis', 'strong', 'delete'].includes(child.type)) return
    const inside = inner()
    return inside && [child.type, ...place, inside]
  })
  if (!inlines.includes(undefined)) return joined(inlines)
}

// What needs more than the library has, and what is chosen to be different.
const waiting = new Map([
  ['handwritten/large-inputs/boundary-nested-quotes-1000', 'nothing: 400 is the limit'],
  ['handwritten/large-inputs/boundary-nested-callouts-300', 'nothing: 200 is the limit'],
  ['handwritten/large-inputs/boundary-nested-callout-titles-300', 'nothing: 133 is the limit'],
])

const strings = (value) => JSON.stringify(value)

function report(name, cases, answers = (texts) => parse(texts).map(ours)) {
  const covered = cases.filter(({ expected }) => expected)
  const got = answers(covered.map(({ text }) => text))
  const waits = ({ id }) => name.includes('pages') && waiting.has(id)
  const wrong = covered
    .map((it, index) => ({ ...it, got: got[index] }))
    // One that waits has to differ, or it is to be taken off the list.
    .filter((it) => (strings(it.expected) !== strings(it.got)) !== waits(it))
  for (const { id } of covered.filter(waits)) console.log(`${name}: ${id} waits for ${waiting.get(id)}`)
  console.log(`${name}: ${covered.length} compared, ${wrong.length} differ, ${cases.length - covered.length} skipped`)
  for (const { id, text, expected, got } of wrong.slice(0, 10)) {
    console.log(`  ${id ?? ''} ${strings(text)}\n    expected ${strings(expected)}\n    got      ${strings(got)}`)
  }
  if (wrong.length || !covered.length) process.exitCode = 1
  return covered
}

let state = BigInt(seed) || 1n
function next(below) {
  state ^= (state << 13n) & 0xffffffffffffffffn
  state ^= state >> 7n
  state ^= (state << 17n) & 0xffffffffffffffffn
  return Number(state % BigInt(below))
}
const general = [
  'a', 'b c', 'é', '🎉', ' ', '  ', '   ', '    ', '\t', '\n', '\n', '\n\n', '\r\n', '\r', '\u00a0',
  '\u000b', '\f', '\u2028', '\u0085', '\ufeff', '*', '_', '`', '[', ']', '\\', '|', '$', '~',
  '#', '^', ' ^b', '\n^b', '# ', '\n## ', ' ##', '\n===', '\n---', '\n***\n', '- - -', '_ __',
]
const code = [
  '`', '`', '``', '```', '````', '\n```', '\n~~~', '\n  ```', '~~~~', '\n', '\n', '\r\n', '\r', '\n    ',
  '\n\t', ' ', '  ', '    ', '\t', 'a', 'b', '\\', '\\', '\\`', '\\~', '\\*', '\\a', '\\\n', 'é', '\u00a0',
]
const containers = [
  '> ', '>', '>\t', '- ', '-', '* ', '+\t', '1. ', '1) ', '2. ', '10. ', '-     ', '1.  ',
  '\n> ', '\n>', '\n> ', '\n- ', '\n- ', '\n* ', '\n1. ', '\n2. ', '\n  - ', '\n   > ', '\n    - ', '\n\t- ',
  '\n ', '\n  ', '\n  ', '\n   ', '\n    ', '\n     ', '\n\t', '\n \t', '\n', '\n', '\n\n', '\n\n', '\r\n', '\r',
  'a', 'b', 'c', 'é', '🎉', ' ', '\t', '\u00a0', '\\\n', '`', '`', '```', '\n```', '\n~~~',
  '# ', '\n# ', '\n===', '\n---', '\n***', '* * *', '_',
]
const html = [
  '<', '<', '>', '>', '/', '</', '/>', '<a', '<a ', '</a>', '<b', '<é', '<div', '\n<div>', '\n<pre>', '</pre>', '<Script',
  '</script>', '<option/>', '<p x', '<!--', '-->', '--', '-', '<?', '?>', '<!A', '<!A b', '<![CDATA[', ']]>', ']]', '!',
  ' ', ' ', ' b', ' c', '=', '="', "='", '"', "'", ' d=e', ' _:.-1', '1', '\t', '\u00a0', '\u00a0', '\u2028', '\ufeff',
  'x://y', '://', ':/', ':', '@', 'mailto:', 'MAILTO:a', 'é', '🎉', '`', '\\', '\n', '\n', '\r\n', '\n\n', '\n> ', '> ', '\n- ',
  '\n  ', '\n    ', '\n#', '\n---', '\n```\n',
]
const names = [
  '&', '&', '&', ';', ';', '#', '&#', '&#x', '&#X', 'x', '1', '65', '3a', 'f', '0', 'amp', 'copy', 'lt', 'gt', 'quot', 'not', 'notin', 'nbsp',
  'frac12', 'Tab', 'NewLine', 'colon', 'ngE', 'a', 'Z', 'é', '\\', '\\', ' ', ' ', '  \n', '\n', '\n\n', '\r', '`', '```', '\n~~~', '<', '>',
  '<x://', '<a@b', '<mailto:', '<b c="', '">', '\n> ', '- ', '\n# ', '\n    ', '&amp;', '&lt', '&#106;', '&#0;', '&Aacute', '&hellip',
]
const marks = [
  '^', ' ^b', '*', '*', '*', '**', '**', '***', '****', '_', '_', '__', '__', '___', '~~', '~~', '~', '~~~', '\\', '\\', '\\*', '\\_', '\\~',
  'a', 'a', 'b', '1', 'é', '🎉', ' ', ' ', '  ', '\t', '\u00a0', '\u2028', '\n', '\n', '  \n', '\r\n', '\\\n', '\n> ', '\n\n',
  '`', '`', '``', '<b c="', '">', '<b>', '</b>', '<!--', '-->', '<x://', '<a@b>', '>', '<?', '?>', '&amp', '&lt;', '[', ']', '!', '|',
]
const links = [
  '[', '[', '[', ']', ']', ']', '](', '](', '](', '](b)', '](b)', '][', '][', '][a]', '[]', '[a]', '![', '![', '!', '(', '(', ')', ')', ')',
  '<', '>', '"', '"', "'", "'", ' "c"', " 'c'", ' (c)', '\n"c"', ' "', " '", 'a', 'a', 'b', 'A', 'é', 'É', '🎉', ' ', ' ', '  ', '\t', '\u00a0', '\u2028',
  '\n', '\n', '\r\n', '\r', '  \n', '\n\n', '\n\n', '\n> ', '\n  ', '\n    ', ']: ', ']:', ':', ']: b\n', '\n[a]: ', '\n\n[a]: b', '\n[b]: <',
  '\\', '\\', '\\[', '\\]', '\\)', '\\(', '\\"', '&amp;', '&copy', '&', '*', '**', '`', '`', '<a b>', '</a>', '<x://y>', '%', '%20', '/', '#', '|',
]
const bare = [
  'www.', 'www.', 'WWW.', 'http://', 'https://', 'https://', 'HTTP://', 'Https://', 'mailto:', '://', '@', '@', '@', 'a@', 'a@b.c', 'www.a.b', 'https://a.b/',
  'a', 'b', 'w', 'h', '1', '.', '.', '.', '-', '_', '_', '+', '/', ':', ':80', '?', '#', ',', ';', '!', '"', "'", '(', '(', ')', ')', ')', '&', '&copy', '&copy;', '&amp;',
  '&#38', '&x;', '=', '*', '*', '**', '~~', '`', '\\', '\\_', '<', '<', '>', '<b>', '<a b>', '</a>', '[', ']', '](b)', '![', '][', '|', 'é', '文', '🎉', '…',
  ' ', ' ', ' ', '\t', '\u00a0', '\u2028', '\ufeff', '\n', '\n', '\r\n', '  \n', '\n\n', '\n> ', '\n- ',
]
const tables = [
  '|', '|', '|', '|', '|', '||', ' | ', '|\n', '\n|', '\n|', '\n', '\n', '\r\n', '\r', '\n\n', '\n-|-\n', '\n|-|\n', '\n-|', '\n|:-:|--:|\n',
  '-', '--', ':', ':-', '-:', '\n> ', '\n  ', '\n    ', '\n- ', '\n# ', '\n===', '\n---', ' ', ' ', '  ', '\t', '\u00a0', '\u2028', '\ufeff',
  'a', 'a', 'b', 'é', '🎉', '\\', '\\', '\\|', '`', '`', '*', '**', '~~', '_', '[', ']', '](b)', '[a]', '![', '<b>', '<x://', '>', '&amp;', 'www.a.b',
]
const texts = (pieces, starts) =>
  Array.from({ length: +count }, (_, index) => {
    const start = starts[index % starts.length]
    return start + Array.from({ length: next(16) }, () => pieces[next(pieces.length)]).join('')
  })
// Obsidian's comments can hide blocks, and remark-parse 8 has none. A `==` ends an address without markers, if there
// was one before it. A tag takes a `_`, and what would be an address, both of which are something else without tags.
const isAddress = /www\.|:\/\/|@/i
// It can be behind an address or an escape too, so only what an entity has is none.
const inTag = '(?:[-_/]|[^\\s\\u2000-\\u206f!-/:-@[-`{-~])'
const isTag = new RegExp(`(?<!(?<!\\\\)&)#${inTag}*(?:_|(?<=www)\\.|://|[\\w.+-]*@)`, 'iu')
const isOther = (text) =>
  /%%/.test(text) || isTag.test(text) || (/==[^]*==/.test(text) && isAddress.test(text))
const hasTable = (blocks) => blocks.some((block) => block[0] === 'table' || (Array.isArray(block.at(-1)) && ['quote', 'item', 'list'].includes(block[0]) && hasTable(block.at(-1))))
// In a table, remark-parse 8 keeps a space after a backslash at the end of a cell, unlike the captures.
const isOtherTable = (text, blocks) => /\\[ \t]+(\||[\r\n]|$)/.test(text) && hasTable(blocks)
const random = (pieces, starts) =>
  texts(pieces, starts).map((text) => {
    const expected = isOther(text) ? undefined : theirs(text)
    return { text, expected: expected && isOtherTable(text, expected) ? undefined : expected }
  })
const lines = report(`remark-parse 8, any text, seed ${seed}`, random(general, ['a', '', 'a\n', mark]))
const compared = report(`remark-parse 8, code, seed ${seed}`, random(code, ['a', '', '```', '    a', '~~~', '`']))
const deep = report(`remark-parse 8, quotes and lists, seed ${seed}`, random(containers, ['', '', 'a', '> ', '- ', '1. ', mark]))
const tags = report(`remark-parse 8, HTML, seed ${seed}`, random(html, ['<', '', 'a <', '<a b', '> <', '- <!', '<b\u00a0', mark]))
for (const kind of ['html', 'address']) {
  const inText = tags.filter(({ expected }) => expected.some((block) => block[0] === 'text' && block[4].some(([it]) => it === kind)))
  console.log(`  ${inText.length} of them with ${kind} in a text`)
}
console.log(`  ${tags.filter(({ expected }) => expected.some(([kind]) => kind === 'html')).length} of them with a block of HTML`)
for (const kind of ['code', 'break']) {
  const has = ({ expected }) =>
    expected.some((block) => block[0] === 'text' && block[4].some((inline) => inline[0] === kind))
  console.log(`  ${compared.filter(has).length} of them with ${kind} in a text`)
}
const marked = report(
  `remark-parse 8, emphasis, seed ${seed}`,
  random(marks, ['', '*', '**', '_', 'a__', '~~', '***', 'a ~~~', '> *', '- _a ', '# ', mark]),
)
const grids = report(
  `remark-parse 8, tables, seed ${seed}`,
  random(tables, ['a|b\n-|-\n', '|a|b|\n|-|-|\n', '|', 'a|\n-|', 'a|b\n', '> |a|\n> |-|\n> ', '- a|b\n  -|-\n  ', 'a\n\n|a|\n|', mark]),
)
console.log(`  ${grids.filter(({ expected }) => hasTable(expected)).length} of them with a table`)
const linked = report(
  `remark-parse 8, links, seed ${seed}`,
  random(links, ['[', '[', '[a](', '[a](b ', '[a]: ', '[a]: b ', '![', '[a][', '[a]\n\n[', '> [', '- [a]: b', '<a b>[', '[a [b](', mark]),
)
const has = (what) => (node) => Array.isArray(node) && (node[0] === what || node.some(has(what)))
for (const what of ['link', 'image', 'reference', 'picture', 'definition']) {
  console.log(`  ${linked.filter(({ expected }) => expected.some(has(what))).length} of them with a ${what}`)
}
const isFound = (node) => Array.isArray(node) && ((['reference', 'picture'].includes(node[0]) && node[3] >= 0) || node.some(isFound))
console.log(`  ${linked.filter(({ expected }) => expected.some(isFound)).length} of them with a reference that has a definition`)
const isLong = (node) => Array.isArray(node) && ((['link', 'image', 'definition'].includes(node[0]) && node[4]) || node.some(isLong))
console.log(`  ${linked.filter(({ expected }) => expected.some(isLong)).length} of them with a title`)
const addressed = report(
  `remark-parse 8, addresses without markers, seed ${seed}`,
  random(bare, ['', 'www.', 'https://a.b', 'a@b.c', 'a@', '*', '_', 'HTTP://a.b', '&copy', '> www.a.b', '- a@b.c', '[a](b)', '# https://', mark]),
)
const isMail = (node) => Array.isArray(node) && ((node[0] === 'address' && /^[^:/]*@/.test(node[3])) || node.some(isMail))
console.log(`  ${addressed.filter(({ expected }) => expected.some(has('address'))).length} of them with an address, ${addressed.filter(({ expected }) => expected.some(isMail)).length} with a mail`)
const nested = ([kind, ...rest]) => (['emphasis', 'strong', 'delete'].includes(kind) ? 1 + Math.max(0, ...rest.at(-1).map(nested)) : 0)
for (const least of [1, 2, 4]) {
  const has = ({ expected }) => expected.some((block) => block[0] === 'text' && block[4].some((it) => nested(it) >= least))
  console.log(`  ${marked.filter(has).length} of them with emphasis ${least} deep or more`)
}
const named = report(
  `remark-parse 8, entities, seed ${seed}`,
  random(names, ['', '&', 'a &#', '``` ', '~~~ &', '<x://', '<x://a?&', '\\&', '> &', mark]),
)
const withEntity = named.filter(({ text, expected }) => /&/.test(text) && /[^\0-\x7f]|[<>"]/.test(strings(expected)))
console.log(`  ${withEntity.length} of them with something that an entity can give`)
// Where an address leads, which is not in the tree. The page has it. Those that run a program are left out.
const url = (text) => {
  const { children } = unified().use(remark, { commonmark: true }).parse(text)
  const [link, ...more] = children[0]?.children ?? []
  if (children.length !== 1 || more.length || link?.type !== 'link' || !text.startsWith('<')) return
  if (/^(javascript|vbscript|data):/i.test(link.url)) return 'none'
  return encodeURI(link.url).replace(/%25([0-9a-f]{2})/gi, '%$1').replaceAll('&', '&amp;')
}
const inside = names.filter((it) => !/[\s<>]/.test(it)).concat(['script:', 'java', 'data', 'vbscript', ':', '//', '/', '%', '%4'])
const addresses = texts(inside, ['<x://', '<a@', '<java', '<&#106;ava', '<mailto:', '<data', '<&Tab;'])
  .map((it, index) => `${it}${['', '://', '@a'][index % 3]}>`)
  .map((text) => ({ text, expected: url(text) }))
const read = report(`remark-parse 8, where addresses lead, seed ${seed}`, addresses, (all) =>
  ask('strict-on', all).map((page) => /<a (?:href="([^"]*)")?/.exec(page)?.[1] ?? 'none'),
)
console.log(`  ${read.filter(({ expected }) => expected === 'none').length} of them run a program`)
// The same for those without markers. The texts have no other links. Not in tables, where a page lacks the cells that
// have no column.
const leadsTo = ({ url: address, children = [] }) =>
  address === undefined ? children.flatMap(leadsTo) : [encodeURI(address).replace(/%25([0-9a-f]{2})/gi, '%$1').replaceAll('&', '&amp;')]
const leading = random(bare.filter((it) => !/[[<]/.test(it)), ['', 'www.', 'https://a.b/', 'a@b.c', '*', 'HTTP://a.b/&', 'www.a.b/%'])
  .map(({ text, expected }) => ({ text, expected: expected && !hasTable(expected) ? leadsTo(unified().use(remark, { commonmark: true }).parse(text)) : undefined }))
const led = report(`remark-parse 8, where addresses without markers lead, seed ${seed}`, leading, (all) =>
  ask('strict-on', all).map((page) => [...page.matchAll(/<a href="([^"]*)" class="external-link"/g)].map(([, href]) => href)),
)
console.log(`  ${led.filter(({ expected }) => expected.length).length} of them have one`)
// Each name, and each number up to beyond the last character.
const escaped = (text) =>
  text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('\u00a0', '&nbsp;')
const every = Object.keys(entities).flatMap((it) => [`&${it};`, `&${it}`, `&${it}a;`, `&${it.toLowerCase()};`])
for (let number = 0; number < 0x110010; number += number < 0x3000 ? 1 : 97) every.push(`&#${number};`, `&#x${number.toString(16)}`)
report(
  'remark-parse 8, all entities',
  every.map((it) => `b${it}b`).map((text) => ({ text, expected: `<p dir="auto">${escaped(decode(text))}</p>` })),
  (all) => ask('strict-on', all),
)
for (const [what, is] of [
  ['a block of code', (block) => block[0] === 'code'],
  ['a line across', (block) => block[0] === 'break'],
  ['a heading', (block) => block[0] === 'text' && block[1]],
]) {
  const count = (cases) => cases.filter(({ expected }) => expected.some(is)).length
  console.log(`  ${count(compared)} of them with ${what}, ${count(lines)} of those above`)
}
const kinds = ['quote', 'item', 'list']
const depth = ([kind, ...rest]) => +kinds.includes(kind) + Math.max(0, ...(kinds.includes(kind) ? rest.at(-1) : []).map(depth))
for (const least of [1, 3, 5]) {
  const count = deep.filter(({ expected }) => Math.max(0, ...expected.map(depth)) >= least).length
  console.log(`  ${count} of those with quotes and lists are ${least} deep or more`)
}

const sections = []
const pages = { 'strict-on': [], 'strict-off': [] }
const known = ['paragraph', 'code', 'yaml', 'heading', 'thematicBreak', 'blockquote', 'callout', 'list', 'table', 'html', 'definition', 'comment', 'math', 'footnoteDefinition', 'text', 'element']
for (const set of ['commonmark', 'gfm', 'handwritten', 'interactions', 'links']) {
  const corpus = join(parity, 'corpus', set)
  const captures = join(parity, 'captures', set)
  for (const entry of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const file = join(entry.parentPath, entry.name)
    const name = file.slice(corpus.length + 1, -3)
    const metadata = join(captures, 'metadata', `${name}.json`)
    if (!existsSync(metadata)) continue
    const { sections: found = [] } = JSON.parse(readFileSync(metadata, 'utf8')).cache ?? {}
    const it = { id: `${set}/${name}`, text: readFileSync(file, 'utf8') }
    const place = ({ line, col, offset }) => `${line} ${col} ${offset}`
    const all = found.map(({ type, position }) => `${type} ${place(position.start)} ${place(position.end)}`)
    const isKnown = found.every(({ type }) => known.includes(type))
    sections.push({ ...it, expected: isKnown ? all.join(',') : undefined })
    for (const [setting, cases] of Object.entries(pages)) {
      const html = join(captures, 'html', setting, `${name}.html`)
      if (!existsSync(html)) continue
      const expected = isKnown ? page(it.text, setting, readFileSync(html, 'utf8')) : undefined
      cases.push({ ...it, expected })
    }
  }
}
report('Obsidian, sections', sections, (texts) => ask('sections', texts))
for (const [setting, cases] of Object.entries(pages)) {
  const compared = report(`Obsidian, pages, ${setting}`, cases, (texts) => ask(setting, texts))
  console.log(`  ${compared.filter(({ expected }) => expected.includes('<code')).length} of them with code`)
  console.log(`  ${compared.filter(({ expected }) => expected.includes('class="math ')).length} of them with maths`)
  console.log(`  ${compared.filter(({ expected }) => expected.includes('<mark')).length} of them with highlights`)
  console.log(`  ${compared.filter(({ expected }) => expected.includes('footnote-ref')).length} of them with footnotes`)
  console.log(`  ${compared.filter(({ expected }) => expected.includes('<input ')).length} of them with tasks`)
  console.log(`  ${compared.filter(({ expected }) => expected.includes('"callout')).length} of them with callouts`)
}

// Formulas are drawn too. Their LaTeX is there.
function formula(html) {
  const latex = /<mjx-math[^>]* data-latex="([^"]*)"/.exec(html)?.[1] ?? 'no LaTeX'
  const names = { quot: '"', lt: '<', gt: '>', nbsp: '\u00a0', amp: '&' }
  return escaped(latex.replace(/&(\w+);/g, (_, name) => names[name]))
}

// Diagrams are drawn. Their source is not in the page, so it is taken from the note, as the judge does.
function undrawn(text, html) {
  const start = '<div class="mermaid node-insert-event">'
  const sources = [...text.matchAll(/^```mermaid\r?\n([^]*?)^```/gm)].map((match) => match[1])
  const parts = html.split(start)
  if (parts.length !== sources.length + 1) return html
  return parts
    .map((part, index) => {
      if (!index) return part
      let depth = 1
      const tags = /<(\/?)div\b/g
      while (depth) depth += tags.exec(part)[1] ? -1 : 1
      const source = escaped(sources[index - 1].replace(/\r\n?/g, '\n'))
      return `${start}${source}${part.slice(tags.lastIndex - 5)}`
    })
    .join('')
}

// The captured page without the colours of code. Nothing, if it has more than we cover.
function page(text, setting, html) {
  // Embeds.
  const outside = text.replace(/^[ >]*(```+|~~~+)[^]*?^[ >]*\1/gm, '').replace(/^\ufeff?---\r?\n[^]*?^---/, '')
  // Addresses without brackets come later. Until HTML is made safe (#322), it is text here.
  const rest = outside.replace(/<[^\s<>*]*(:\/\/|@)[^\s<>*]*>/g, '')
  if (html.includes('external-link') && /:\/\/|@|www\./.test(rest.replace(/(?<!\])\](\(|:)\s*<?\S*/g, ']'))) return
  if (/!\[\[|<[!?/a-z]/i.test(rest) || /internal-embed|src="app:/.test(html)) return
  // The library reads no more than 100 inlines in one another.
  if (/(\^\[){101}/.test(rest)) return
  html = undrawn(text, html)
  // They have a random number.
  html = html.replace(/("#?fn(?:ref)?-[\d-]+-)[\da-f]{16}"/g, (_, start) => `${start}${'0'.repeat(16)}"`)
  const formulas = []
  html = html.replace(/<mjx-container[^]*?<\/mjx-container>(<\/span>)?/g, (drawn, end = '') => `\0${formulas.push(formula(drawn) + end) - 1}\0`)
  if (/<(?!\/?(?:(?:p|h\d|hr|input|sup|section|pre|code|br|blockquote|[uo]l|li|span|button|svg|rect|circle|path|em|strong|del|mark|table|thead|tbody|tr|t[hd])\b|a class="(?:internal-link|tag|footnote-link|footnote-backref footnote-link)"|a (?:href="[^"]*" )?(?:data-href|title|class)="|img src=|\/a>|div class="(?:mermaid|math) |div class="(?:footnotes|callout[- a-z]*)"|div>))/.test(html)) return
  return html.replace(/<span class="token[^>]*>|<\/span>/g, '').replace(/\0(\d+)\0/g, (_, index) => formulas[index])
}
