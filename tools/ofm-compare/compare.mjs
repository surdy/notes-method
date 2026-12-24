// Compares notesmith-ofm with remark-parse 8 on random texts, and with Obsidian on the committed
// captures: the kinds and places of blocks, the places of inlines, and the text of everything. Only
// notes that are made of what the parser covers count. The others are skipped, and their number is
// printed.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import remark from 'remark-parse'
import unified from 'unified'

const [program, parity, count, seed] = process.argv.slice(2)
const mark = '\ufeff'

// The tree of each text, with offsets in UTF-16. Obsidian does not count the first byte order mark.
function parse(texts) {
  const input = Buffer.concat(
    texts.flatMap((text) => [Buffer.from(`${Buffer.byteLength(text)}\n`), Buffer.from(text)]),
  )
  const run = spawnSync(program, { input, maxBuffer: 1 << 30 })
  if (run.status !== 0) throw new Error(`${program} failed: ${run.stderr}`)
  const lines = run.stdout.toString().split('\n')
  return texts.map((text, index) => {
    const bytes = Buffer.from(text)
    const units = (offset) =>
      bytes.subarray(0, offset).toString().length - (text.startsWith(mark) ? 1 : 0)
    const root = { children: [] }
    const open = [root]
    for (const line of lines[index].split(',').filter(Boolean)) {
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
  kind === 'LineEnding' ? '\n'
  : kind === 'Escape' ? source.slice(1)
  : kind === 'Text' ? source
  : children.filter((child) => child.kind !== 'Info').map(value).join('')

// The same for both: [kind, start, end, text], and inlines as text with nodes in between.
function ours(blocks) {
  return blocks.map((block) => {
    const { kind, start, end, children } = block
    if (kind === 'Frontmatter') return ['yaml', start, end]
    if (kind !== 'Paragraph') {
      const info = children.find((child) => child.kind === 'Info')
      const [, lang, meta] = /^([^ \t]*)[ \t]*([^]*)$/.exec(info ? value(info) : '')
      return ['code', start, end, lang, meta, value(block)]
    }
    const inlines = children.map((child) =>
      child.kind === 'CodeSpan' ? ['code', child.start, child.end, value(child)]
      : child.kind === 'HardBreak' ? ['break', child.start, child.end]
      : value(child),
    )
    return ['paragraph', start, end, joined(inlines)]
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

// Obsidian drops the first byte order mark before its parser.
function theirs(note) {
  const text = note.startsWith(mark) ? note.slice(1) : note
  const { children } = unified().use(remark, { commonmark: true }).parse(text)
  const blocks = children.map((block) => {
    const place = [block.position.start.offset, block.position.end.offset]
    // It keeps spaces after the last word of a fence, but only if the text ends there too. We never do.
    const meta = (block.meta ?? '').replace(/[ \t]+$/, '')
    if (block.type === 'code') return ['code', ...place, block.lang ?? '', meta, block.value]
    if (block.type !== 'paragraph') return
    const inlines = block.children.map((child) => {
      const place = [child.position.start.offset, child.position.end.offset]
      if (child.type === 'text') return child.value
      if (child.type === 'inlineCode') return ['code', ...place, child.value]
      // One of two spaces is not covered.
      if (child.type === 'break' && text[place[0]] === '\\') return ['break', ...place]
    })
    if (!inlines.includes(undefined)) return ['paragraph', ...place, joined(inlines)]
  })
  if (!blocks.includes(undefined)) return blocks
}

const strings = (value) => JSON.stringify(value)

function report(name, cases, change = ours) {
  const covered = cases.filter(({ expected }) => expected)
  const trees = parse(covered.map(({ text }) => text))
  const wrong = covered
    .map((it, index) => ({ ...it, got: change(trees[index]) }))
    .filter(({ expected, got }) => strings(expected) !== strings(got))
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
]
const code = [
  '`', '`', '``', '```', '````', '\n```', '\n~~~', '\n  ```', '~~~~', '\n', '\n', '\r\n', '\r', '\n    ',
  '\n\t', ' ', '  ', '    ', '\t', 'a', 'b', '\\', '\\', '\\`', '\\~', '\\*', '\\a', '\\\n', 'é', '\u00a0',
]
function random(pieces, starts) {
  return Array.from({ length: +count }, (_, index) => {
    const start = starts[index % starts.length]
    const text = start + Array.from({ length: next(16) }, () => pieces[next(pieces.length)]).join('')
    return { text, expected: theirs(text) }
  })
}
report(`remark-parse 8, any text, seed ${seed}`, random(general, ['a', '', 'a\n', mark]))
const compared = report(`remark-parse 8, code, seed ${seed}`, random(code, ['a', '', '```', '    a', '~~~', '`']))
for (const kind of ['code', 'break']) {
  const has = ({ expected }) =>
    expected.some((block) => block[0] === 'paragraph' && block[3].some((inline) => inline[0] === kind))
  console.log(`  ${compared.filter(has).length} of them with ${kind} in a paragraph`)
}
const has = ({ expected }) => expected.some((block) => block[0] === 'code')
console.log(`  ${compared.filter(has).length} of them with a block of code`)

const kinds = { paragraph: 'paragraph', code: 'code', yaml: 'yaml' }
const sections = []
const pages = []
for (const set of ['commonmark', 'gfm', 'handwritten']) {
  const corpus = join(parity, 'corpus', set)
  for (const entry of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const file = join(entry.parentPath, entry.name)
    const name = file.slice(corpus.length + 1, -3)
    const metadata = join(parity, 'captures', set, 'metadata', `${name}.json`)
    if (!existsSync(metadata)) continue
    const { sections: found = [], blocks } = JSON.parse(readFileSync(metadata, 'utf8')).cache ?? {}
    // `blocks` has those with a block id.
    const isKnown = !blocks && found.every(({ type }) => type in kinds)
    const it = { id: `${set}/${name}`, text: readFileSync(file, 'utf8') }
    const expected = isKnown
      ? found.map(({ type, position: { start, end } }) => [kinds[type], start.offset, end.offset])
      : undefined
    sections.push({ ...it, expected })
    const html = join(parity, 'captures', set, 'html', 'strict-on', `${name}.html`)
    if (existsSync(html)) {
      const page = isKnown ? captured(it.text, readFileSync(html, 'utf8')) : undefined
      pages.push({ ...it, expected: page })
    }
  }
}
report('Obsidian, places of blocks', sections, (blocks) => ours(blocks).map((block) => block.slice(0, 3)))
const shown = report('Obsidian, HTML', pages, page)
console.log(`  ${shown.filter(({ expected }) => expected.includes('<code>')).length} of them with code`)

// The captured HTML without what only the page needs. Nothing, if it has more than we cover.
function captured(text, html) {
  // Entities, other breaks, images, a character that HTML drops, and what leaves no trace.
  if (/&|%%|\^|<|==|  \r?\n|!\[|\0/.test(text.replace(/^(```+|~~~+)[^]*?^\1/gm, ''))) return
  html = html
    .replace(/<button class="copy-code-button">.*?<\/button>/gs, '')
    .replace(/<pre class="frontmatter[^]*?<\/pre>\n?/, '')
    .replace(/<\/?span[^>]*>/g, '')
    .replace(/<(p|pre|code)( [^>]*)?>/g, '<$1>')
  if (/<(?!\/?(p|pre|code|br)>)/.test(html)) return
  return html
    .replaceAll('&nbsp;', '\u00a0').replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&amp;', '&')
    .replace(/\s*\n\s*/g, '\n').trim()
}

// The same from the tree, only for the comparison. The real writer comes later.
function page(blocks) {
  const html = ours(blocks).map(([kind, , , ...rest]) => {
    if (kind === 'yaml') return ''
    if (kind === 'code') return `<pre><code>${rest[2] && `${rest[2]}\n`}</code></pre>`
    const inlines = rest[0].map((inline) =>
      typeof inline === 'string' ? inline
      : inline[0] === 'break' ? '<br>\n'
      : `<code>${inline[3].replaceAll('\n', ' ')}</code>`,
    )
    return `<p>${inlines.join('')}</p>`
  })
  return html.filter(Boolean).join('\n').replace(/\s*\n\s*/g, '\n').trim()
}
