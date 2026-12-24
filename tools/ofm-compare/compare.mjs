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
  kind === 'LineEnding' ? '\n'
  : kind === 'Escape' ? source.slice(1)
  : kind === 'Text' ? source
  : children.filter((child) => child.kind !== 'Info').map(value).join('')

// The same for both: [kind, start, end, text], and inlines as text with nodes in between.
function ours(blocks) {
  return blocks.map((block) => {
    const { kind, start, end, children } = block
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

function report(name, cases, answers = (texts) => parse(texts).map(ours)) {
  const covered = cases.filter(({ expected }) => expected)
  const got = answers(covered.map(({ text }) => text))
  const wrong = covered
    .map((it, index) => ({ ...it, got: got[index] }))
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

const sections = []
const pages = { 'strict-on': [], 'strict-off': [] }
const known = ['paragraph', 'code', 'yaml']
for (const set of ['commonmark', 'gfm', 'handwritten']) {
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

// The captured page without the colours of code. Nothing, if it has more than we cover.
function page(text, setting, html) {
  // Entities, footnotes and block ids, comments, images, tags in a text, and breaks of two spaces.
  const outside = text.replace(/^(```+|~~~+)[^]*?^\1/gm, '').replace(/^\ufeff?---\r?\n[^]*?^---/, '')
  if (/&\w|&#|\^|%%|!\\?\[|\]:|\]\(|\]\[|<[!?/a-z]/i.test(outside)) return
  if (/^(```|~~~).*&/m.test(text)) return
  if (setting === 'strict-on' && /  \r?\n/.test(outside)) return
  // Diagrams are drawn, and their source is not in the page.
  if (/<(?!\/?(p|pre|code|br|span|button|svg|rect|path)\b)/.test(html)) return
  return html.replace(/<span class="token[^>]*>|<\/span>/g, '')
}
