// Compares notesmith-ofm with remark-parse 8 on random texts: the kinds and places of blocks, the
// places of inlines, and the text of everything. Then with Obsidian on the committed captures: the
// sections, and each byte of the pages, but for the colours of code. Only notes that are made of what
// the parser covers count. The others are skipped, and their number is printed.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import remark from 'remark-parse'
import unified from 'unified'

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
      const [depth, kind, start, end] = line.split(' ')
      const source = bytes.subarray(+start, +end).toString()
      const node = { kind, start: units(+start), end: units(+end), source, children: [] }
      open[depth - 1].children.push(node)
      open[depth] = node
    }
    return root.children
  })
}

// What a node stands for.
const value = ({ kind, source, children }) =>
  kind === 'Escape' ? source.slice(1)
  : kind === 'Text' ? source.replace(/\r\n?/g, '\n')
  : children.filter((child) => child.kind !== 'Info').map(value).join('')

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
    if (/Code$/.test(kind)) {
      const info = children.find((child) => child.kind === 'Info')
      const [, lang, meta] = /^([^ \t]*)[ \t]*([^]*)$/.exec(info ? value(info) : '')
      return ['code', start, end, lang, meta, value(block)]
    }
    const inlines = children.map((child) =>
      child.kind === 'CodeSpan' ? ['code', child.start, child.end, value(child)]
      : child.kind === 'HardBreak' ? ['break', child.start]
      : child.kind === 'InlineHtml' ? ['html', child.start, child.end, value(child)]
      : child.kind === 'Address' ? ['address', child.start, child.end, value(child)]
      : value(child),
    )
    // `Heading(1)`
    const level = /\d/.exec(kind)?.[0] ?? 0
    return ['text', +level, start, end, joined(inlines)]
  })
}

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
  // Nor maths, where what is in it is no block.
  if (/(^|[\r\n\ufeff])[ \t]*\$\$[ \t]*([\r\n]|$)/.test(note)) return
  const text = note.startsWith(mark) ? note.slice(1) : note
  const blocks = theirBlocks(unified().use(remark, { commonmark: true }).parse(text), text)
  // After another mark, it counts one too few for the first line of what is in a container.
  const isNested = blocks?.some(([kind]) => kind === 'quote' || kind === 'list')
  if (!isNested || !text.startsWith(mark)) return blocks
}

// Nothing, if one of them is not covered.
function theirBlocks(parent, text) {
  const blocks = parent.children.map((block) => {
    const place = [block.position.start.offset, block.position.end.offset]
    if (['blockquote', 'list', 'listItem'].includes(block.type)) {
      // Tasks are not read yet, but remark-parse takes their marks off the text.
      const inside = typeof block.checked === 'boolean' ? undefined : theirBlocks(block, text)
      if (!inside) return
      if (block.type === 'blockquote') return ['quote', ...place, inside]
      if (block.type === 'listItem') return ['item', ...place, inside]
      const isLoose = block.spread || block.children.some((item) => item.spread)
      return ['list', ...place, block.start, isLoose, inside]
    }
    // It keeps spaces after the last word of a fence, but only if the text ends there too. We never do.
    const meta = (block.meta ?? '').replace(/[ \t]+$/, '')
    if (block.type === 'code') return ['code', ...place, block.lang ?? '', meta, block.value]
    if (block.type === 'thematicBreak') return ['break', ...place]
    if (block.type === 'html') return ['html', ...place, block.value]
    if (!['paragraph', 'heading'].includes(block.type)) return
    const inlines = block.children.map((child) => {
      const place = [child.position.start.offset, child.position.end.offset]
      if (child.type === 'text') return child.value
      if (child.type === 'inlineCode') return ['code', ...place, child.value]
      if (child.type === 'html') return ['html', ...place, child.value]
      // Those without `<…>` are not covered.
      if (child.type === 'link' && text[place[0]] === '<') return ['address', ...place, child.children[0].value]
      // It ends behind what a container takes off the next line, where ours ends with its line ending.
      if (child.type === 'break') return ['break', place[0]]
    })
    if (!inlines.includes(undefined)) return ['text', block.depth ?? 0, ...place, joined(inlines)]
  })
  if (!blocks.includes(undefined)) return blocks
}

// What needs more than the library has, and what is chosen to be different.
const waiting = new Map([
  ['commonmark/entity-and-numeric-character-references/977eed4b55', 'entities: its language is `f&ouml;&ouml;`'],
  ['handwritten/large-inputs/boundary-nested-quotes-1000', 'nothing: 400 is the limit'],
  ['handwritten/code-blocks/malformed-language-with-form-feed', 'nothing: no note may add a class'],
  ['handwritten/code-blocks/unicode-language-with-nbsp', 'nothing: no note may add a class'],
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
  '#', '# ', '\n## ', ' ##', '\n===', '\n---', '\n***\n', '- - -', '_ __',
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
function random(pieces, starts) {
  return Array.from({ length: +count }, (_, index) => {
    const start = starts[index % starts.length]
    const text = start + Array.from({ length: next(16) }, () => pieces[next(pieces.length)]).join('')
    return { text, expected: theirs(text) }
  })
}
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
const known = ['paragraph', 'code', 'yaml', 'heading', 'thematicBreak', 'blockquote', 'list', 'html']
for (const set of ['commonmark', 'gfm', 'handwritten', 'interactions', 'links']) {
  const corpus = join(parity, 'corpus', set)
  const captures = join(parity, 'captures', set)
  for (const entry of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const file = join(entry.parentPath, entry.name)
    const name = file.slice(corpus.length + 1, -3)
    const metadata = join(captures, 'metadata', `${name}.json`)
    if (!existsSync(metadata)) continue
    const { sections: found = [], blocks } = JSON.parse(readFileSync(metadata, 'utf8')).cache ?? {}
    const it = { id: `${set}/${name}`, text: readFileSync(file, 'utf8') }
    const place = ({ line, col, offset }) => `${line} ${col} ${offset}`
    const all = found.map(({ type, position }) => `${type} ${place(position.start)} ${place(position.end)}`)
    // `blocks` has those with a block id.
    const isKnown = !blocks && found.every(({ type }) => known.includes(type))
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
      const source = sources[index - 1].replace(/\r\n?/g, '\n').replace(/&/g, '&amp;')
      return `${start}${source.replace(/</g, '&lt;').replace(/>/g, '&gt;')}${part.slice(tags.lastIndex - 5)}`
    })
    .join('')
}

// The captured page without the colours of code. Nothing, if it has more than we cover.
function page(text, setting, html) {
  // Entities, footnotes and block ids, comments, images, and tags in a text.
  const outside = text.replace(/^[ >]*(```+|~~~+)[^]*?^[ >]*\1/gm, '').replace(/^\ufeff?---\r?\n[^]*?^---/, '')
  // Addresses without brackets come later. Until HTML is made safe (#322), it is text here.
  const rest = outside.replace(/<[^\s<>]*(:\/\/|@)[^\s<>]*>/g, '')
  if (html.includes('external-link') && /:\/\/|@|www\./.test(rest)) return
  if (/&\w|&#|\^|%%|!\\?\[|\]:|\]\(|\]\[|<[!?/a-z]/i.test(rest)) return
  // Tasks are items with a class of their own.
  if (html.includes('task-list')) return
  html = undrawn(text, html)
  if (/<(?!\/?(?:(?:p|h\d|hr|pre|code|br|blockquote|[uo]l|li|span|button|svg|rect|path)\b|a class="internal-link"|a href="[^"]*" class="external-link"|\/a>|div class="mermaid |div>))/.test(html)) return
  return html.replace(/<span class="token[^>]*>|<\/span>/g, '')
}
