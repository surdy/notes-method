// Compares the properties of notesmith-ofm with those of the public package `yaml`: on the notes of the corpus, where
// both have to give what Obsidian does, and on random YAML. The package is run, and its source is not read.
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { parse } from 'yaml'

const [program, parity, count, seed] = process.argv.slice(2)

// What the library says about each text, see examples/tree.rs.
function ask(texts) {
  const input = Buffer.concat(texts.flatMap((text) => [Buffer.from(`${Buffer.byteLength(text)}\n`), Buffer.from(text)]))
  const run = spawnSync(program, ['properties'], { input, maxBuffer: 1 << 30 })
  if (run.status !== 0) throw new Error(`${program} failed: ${run.stderr}`)
  let at = 0
  return texts.map(() => {
    const end = run.stdout.indexOf('\n', at)
    at = end + 1 + Number(run.stdout.subarray(at, end))
    return JSON.parse(run.stdout.subarray(end + 1, at).toString())
  })
}
// In the form of examples/tree.rs, in which the order of keys counts.
const encoded = (value) => {
  if (value === undefined) return null
  if (typeof value === 'number') return { $number: (Object.is(value, -0) ? '-0' : `${value}`).replace('Infinity', 'inf') }
  // Half of a surrogate pair is no text for the library, which has U+FFFD then.
  if (typeof value === 'string') return value.toWellFormed()
  if (Array.isArray(value)) return value.map(encoded)
  if (value === null || typeof value !== 'object') return value
  // Infinite numbers in the captures.
  if (typeof value.$number === 'string') return { $number: value.$number.replace('Infinity', 'inf') }
  return { $mapping: Object.entries(value).map(([key, it]) => [key.toWellFormed(), encoded(it)]) }
}
const theirs = (text) => {
  try {
    // A CR alone ends a line for Obsidian, by properties/boundary-yaml-cr-in-text.
    const found = encoded(parse(text.replace(/\r(?!\n)/g, '\n'), { logLevel: 'error' }))
    return found?.$mapping?.length ? found : null
  } catch {
    // Also for a list or a mapping that has an alias for itself. The package gives it, but a tree cannot.
    return null
  }
}
// Rust prints large and small numbers without an exponent.
const same = (a, b) => {
  if (a?.$number && b?.$number) return a.$number === b.$number || Number(a.$number) === Number(b.$number)
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((it, index) => same(it, b[index]))
  if (a?.$mapping && b?.$mapping) return same(a.$mapping, b.$mapping)
  return isDeepStrictEqual(a, b)
}
const keys = (value) =>
  Array.isArray(value) ? value.flatMap(keys) : (value?.$mapping ?? []).flatMap(([key, it]) => [key, ...keys(it)])
const isWritten = (key) => /^[[{]/.test(key)
// The same without the names of keys that are lists or mappings.
const nameless = (value) =>
  Array.isArray(value) ? value.map(nameless)
  : value?.$mapping ? { $mapping: value.$mapping.map(([key, it]) => [isWritten(key) ? '' : key, nameless(it)]) }
  : value
// The text without some lines that are further in than a `?` above them, or a list right below it. Something has to be
// left behind that `?`, which is the key, so that a mistake in the key itself is none of these.
function dropped(text) {
  const all = text.split(/(?<=\r\n|\n|\r(?!\n))/)
  const found = []
  all.forEach((line, at) => {
    const column = /^[ -]*\?(?=\s|$)/.exec(line)?.[0].length - 1
    if (isNaN(column)) return
    const belongs = (it) => /^\s*$/.test(it) || it.search(/[^ ]/) > column || (it.search(/[^ ]/) === column && it[column] === '-')
    let end = at + 1
    while (end < all.length && belongs(all[end])) end++
    for (let from = at + 1; from < end; from++) {
      if (!all.slice(at, from).join('').slice(column + 1).trim()) continue
      for (let to = from + 1; to <= end; to++) found.push(all.toSpliced(from, to - from).join(''))
    }
  })
  return found
}
// The text without the end of a line that has a `?` above it or before it, or a list right below. What is left has to have
// something behind that `?`.
function cut(text) {
  const found = []
  for (const { index } of text.matchAll(/(?<=^[ -]*)\?(?=\s)/gm)) {
    for (let from = index + 2; from < text.length; from++) {
      if (!text.slice(index + 1, from).trim()) continue
      const end = text.slice(from).search(/[\r\n]|$/)
      if (end) found.push(text.slice(0, from) + text.slice(from + end))
    }
  }
  return found
}
// The same with all names of keys in one line.
const joined = (value) =>
  Array.isArray(value) ? value.map(joined)
  : value?.$mapping ? { $mapping: value.$mapping.map(([key, it]) => [isWritten(key) ? key.replace(/\s+/g, ' ') : key, joined(it)]) }
  : value
// Where the library differs from the package, and no capture says what Obsidian does. Each is under "Open" in the design. A
// text that differs has to be one of these, and those that do not differ do not matter here.
const known = Object.entries({
  'a mistake in what is dropped after a key with a `?`': (text, expected, got) => !expected && got && dropped(text).some((rest) => same(theirs(rest), got)),
  'what is right behind the text of a key with a `?`, which the package drops and which is malformed here': (text, expected, got) =>
    expected && !got && cut(text).some((rest) => same(theirs(rest), expected)),
  'a tab behind spaces and before a `:` that has no key': (text, expected, got) => expected && !got && /^ +\t[ \t]*:(?=\s|$)/m.test(text),
  'lines in a name of a key that is a list or a mapping, with an anchor or a tag in it': (_, expected, got) =>
    expected && got && keys(expected).some((key) => isWritten(key) && /(?:^|[\s\[{])[&!]/.test(key)) && same(joined(expected), joined(got)),
  'comments, blank lines and line endings of texts in a name of a key that is a list or a mapping': (_, expected, got) =>
    expected && got && keys(expected).some((key) => isWritten(key) && /#|\n\s*\n/.test(key)) && same(nameless(expected), nameless(got)),
})
function report(name, cases) {
  const got = ask(cases.map(({ text }) => text))
  const all = cases.map((it, index) => ({ ...it, got: got[index] })).filter((it) => !same(it.expected, it.got))
  const why = ({ text, expected, got }) => known.find(([, is]) => is(text, expected, got))?.[0]
  const wrong = all.filter((it) => it.id || !why(it))
  console.log(`${name}: ${cases.length} compared, ${wrong.length} differ, ${cases.filter((it) => it.expected).length} have properties`)
  for (const { id = '', text, expected, got } of wrong.slice(0, 10)) {
    console.log(`  ${id} ${JSON.stringify(text)}\n    expected ${JSON.stringify(expected)}\n    got      ${JSON.stringify(got)}`)
  }
  for (const [reason] of known) {
    const some = all.filter((it) => !wrong.includes(it) && why(it) === reason)
    if (some.length) console.log(`  ${some.length} for a known reason, ${reason}, such as ${JSON.stringify(some[0].text)}`)
  }
  if (wrong.length || !cases.length) process.exitCode = 1
}

const notes = []
const fences = /^\ufeff*---[ \t]*(?:\r\n?|\n)([^]*?)(?:(?<=[\r\n])|\r\n?|\n)---[ \t]*(?:[\r\n]|$)/
for (const set of readdirSync(join(parity, 'captures'))) {
  // The vaults of other tests are elsewhere.
  const places = [join(parity, 'corpus'), join(parity, '..'), join(parity, '../..')]
  const corpus = places.map((it) => join(it, set)).find((it) => existsSync(it))
  for (const entry of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const file = join(entry.parentPath, entry.name)
    const name = file.slice(corpus.length + 1, -3)
    const metadata = join(parity, 'captures', set, 'metadata', `${name}.json`)
    if (!existsSync(metadata)) continue
    const { sections = [], frontmatter } = JSON.parse(readFileSync(metadata, 'utf8')).cache ?? {}
    if (sections[0]?.type !== 'yaml') continue
    const text = fences.exec(readFileSync(file, 'utf8'))?.[1]
    if (text === undefined) throw new Error(`${name} has no fences`)
    notes.push({ id: `${set}/${name}`, text, expected: frontmatter ? encoded(frontmatter) : null })
  }
}
const isWrong = notes.filter(({ text, expected }) => !same(theirs(text), expected))
console.log(`yaml ${notes.length} notes of the corpus, ${isWrong.length} not as in Obsidian ${isWrong.map(({ id }) => id)}`)
if (isWrong.length) process.exitCode = 1
report('Obsidian, properties', notes)

let state = (BigInt(seed) * 0x9e3779b97f4a7c15n) & 0xffffffffffffffffn || 1n
function next(below) {
  state ^= (state << 13n) & 0xffffffffffffffffn
  state ^= state >> 7n
  state ^= (state << 17n) & 0xffffffffffffffffn
  return Number(state % BigInt(below))
}
const one = (list) => list[next(list.length)]
const some = (most, make) => Array.from({ length: 1 + next(most) }, make)
// **A new rule adds its marks here.**
const lines = [
  'a: b', 'a: 1', '- c', 'k: "x"', "k: 'y'", 'a:', '  b: c', '  - d', '- ', '# n', 'x: [1, 2]', 'm: {a: 1}', 't: |', 't: >', '  text', '',
  '   more', 'd: 2025-01-01', 'u: http://a.b/c', 'z: a # b', 'z: a#b', 'l: "[[T]]"', 'l: [[T]]', 'e: - x', 'e: *x', 'n: &x 1', 'q: !!str 1',
  'p: >-', 'p: |+', 'q: @me', 'q: `a`', 'q: %a', '"a b": 1', '? a', ': b', 'a : b', 'A: yes', 'v: "a', 'v: "a\\d"', 'v: a: b', 'v: [a', 'v: ]',
  '...', 'a:\t', '\ta: 1', '\ta', 'a: "b" c', 'v: {a', 'n: 0o7', 'n: +1', 'n: 1.', 'n: -.5', 'n: 1e21', '1: a', '"1": a', '2: b', 'true: a',
  'null: a', 'a: ,b', 'a: b,c', 'a: [a,,b]', 'a: [a,]', 'a: ~', '- - a', '- a: 1', '  b: 2', 'a: !x b', 'é: "\\u00e9"', 'a: ? b', 'tags: #x',
  't: |2', 'a: "x', '  y"', 'k: "b\\nc"', 'k: "\\"b\\" \\\\"', 'title: {{title}}', '[b]: 1', '{{b}}: 1', '? [b]', '\ufeffb: 1', '? [a, # n\n   b]', '? - a\n\n  - b', '{{long name long name long name long name long name long name long name long name long name }}: 1', '  : c', '{a: 1, b: ![true]}', '- "[[A]]"', '  - "[[A]]"', '  - "[A](b.md)"', '  - \'[[A|b]]\'', "a: 'it''s'", '<<: {b: 1}', 'a: *x', 'b: &x {c: 1}', '&x k: 1', '&x', '!x', 'a: "x\\', 'n: 010', 'n: 0x1F',
  `? ["${'long'.repeat(30)}"]`, `? {"${'long '.repeat(15)}${'word'.repeat(20)}": b}`, `? {${'key'.repeat(19)}: "${'long '.repeat(20)}"}`,
]
const marks = [...' \n\t:-[]{}"\'#&*!|>,?a1%@`\\', '\r\n', ': ', '\n  ', '\n- ']
const changed = (text) => {
  for (let more = 1 + next(3); more; more--) {
    const at = next(text.length + 1)
    const kind = next(9)
    text = text.slice(0, at) + (kind < 4 ? '' : kind < 8 ? one(marks) : one(lines)) + text.slice(at + (kind < 4 ? 1 : 0))
  }
  return text
}
const real = notes.map(({ text }) => text).filter((text) => text.length < 600)
const characters = [...'ab1:: -[]{},"\'|?\n\n&*!#>', '  ', ': ', '\n- ', '\n  ']
const random = (make) => {
  // Without those that end the properties, or whose last CR gets the line ending below it.
  const isYaml = (text) => !/^---[ \t]*\r?$|\r$(?!\n)/m.test(text) && text.isWellFormed()
  const texts = Array.from({ length: Math.ceil(count / 10) }, make).filter(isYaml)
  return texts.map((text) => ({ text, expected: theirs(text) }))
}
report(`yaml, lines, seed ${seed}`, random(() => some(6, () => one(lines)).join('\n')))
report(`yaml, changed properties of the corpus, seed ${seed}`, random(() => changed(one(real))))
report(`yaml, characters, seed ${seed}`, random(() => some(16, () => one(characters)).join('')))
