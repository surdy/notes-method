// Compares the blocks of notesmith-ofm with those of remark-parse 8 on random texts, and with
// Obsidian's on the committed captures. Only notes that are made of what the parser covers count.
// The others are skipped, and their number is printed.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import remark from 'remark-parse'
import unified from 'unified'

const [program, parity, count, seed] = process.argv.slice(2)
const mark = '\ufeff'

// Obsidian does not count the first byte order mark, and we count bytes.
function ours(texts) {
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
    return lines[index].split(',').filter(Boolean).map((block) => {
      const [kind, start, end] = block.split(' ')
      return `${kind} ${units(+start)} ${units(+end)}`
    })
  })
}

function report(name, cases) {
  const covered = cases.filter(({ expected }) => expected)
  const got = ours(covered.map(({ text }) => text))
  const wrong = covered.filter(({ expected }, index) => `${expected}` !== `${got[index]}`)
  console.log(`${name}: ${covered.length} compared, ${wrong.length} differ, ${cases.length - covered.length} skipped`)
  for (const { id, text, expected } of wrong.slice(0, 10)) {
    console.log(`  ${id ?? ''} ${JSON.stringify(text)}\n    expected ${expected}\n    got      ${got[covered.findIndex((it) => it.text === text)]}`)
  }
  if (wrong.length || !covered.length) process.exitCode = 1
}

const kinds = { paragraph: 'Paragraph', yaml: 'Frontmatter' }

function remarkBlocks(text) {
  const { children } = unified().use(remark, { commonmark: true }).parse(text.replace(mark, ''))
  if (children.some(({ type }) => type !== 'paragraph')) return
  return children.map(({ position: { start, end } }) => `Paragraph ${start.offset} ${end.offset}`)
}

let state = BigInt(seed) || 1n
function next(below) {
  state ^= (state << 13n) & 0xffffffffffffffffn
  state ^= state >> 7n
  state ^= (state << 17n) & 0xffffffffffffffffn
  return Number(state % BigInt(below))
}
const pieces = [
  'a', 'b c', 'é', '🎉', ' ', '  ', '   ', '    ', '\t', '\n', '\n', '\n\n', '\r\n', '\r', '\u00a0',
  '\u000b', '\f', '\u2028', '\u0085', '\ufeff', '*', '_', '`', '[', ']', '\\', '&copy', '|', '$',
]
const random = Array.from({ length: +count }, (_, index) => {
  // Without a letter at the start, most would be code.
  const start = ['a', '', 'a\n', mark][index % 4]
  const text = start + Array.from({ length: next(16) }, () => pieces[next(pieces.length)]).join('')
  // A mark that starts the text is dropped once by Obsidian, before its parser.
  return { text, expected: remarkBlocks(text.startsWith(mark) ? text : `${mark}${text}`) }
})
report(`remark-parse 8, seed ${seed}`, random)

const captured = []
for (const set of ['commonmark', 'gfm', 'handwritten']) {
  const corpus = join(parity, 'corpus', set)
  for (const entry of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const file = join(entry.parentPath, entry.name)
    const id = file.slice(corpus.length + 1, -3)
    const metadata = join(parity, 'captures', set, 'metadata', `${id}.json`)
    if (!existsSync(metadata)) continue
    const sections = JSON.parse(readFileSync(metadata, 'utf8')).cache?.sections ?? []
    const known = sections.every(({ type }) => type in kinds)
    captured.push({
      id: `${set}/${id}`,
      text: readFileSync(file, 'utf8'),
      expected: known
        ? sections.map(({ type, position: { start, end } }) => `${kinds[type]} ${start.offset} ${end.offset}`)
        : undefined,
    })
  }
}
report('Obsidian', captured)
