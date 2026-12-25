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
  if (Array.isArray(value)) return value.map(encoded)
  if (value === null || typeof value !== 'object') return value
  // Infinite numbers in the captures.
  if (typeof value.$number === 'string') return { $number: value.$number.replace('Infinity', 'inf') }
  return { $mapping: Object.entries(value).map(([key, it]) => [key, encoded(it)]) }
}
const theirs = (text) => {
  try {
    const found = encoded(parse(text, { logLevel: 'error' }))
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
// And without the marks in them, which leaves the texts.
const unmarked = (value) =>
  Array.isArray(value) ? value.map(unmarked)
  : value?.$mapping ? { $mapping: value.$mapping.map(([key, it]) => [key.replace(/[?:"'\\{}\s]/g, ''), unmarked(it)]) }
  : value
// Where the library differs from the package, and no capture says what Obsidian does. Each is under "Open" in the design. A
// text that differs has to be one of these, and those that do not differ do not matter here.
const isLess = (rule) => (text, expected, got) => expected && !got && rule.test(text)
const isMore = (rule) => (text, expected, got) => !expected && got && rule.test(text)
const known = Object.entries({
  'a name of a key that has several lines, an anchor or a tag': (_, expected, got) =>
    expected && got && keys(expected).some((key) => isWritten(key) && /[\n&!]/.test(key)) && same(nameless(expected), nameless(got)),
  'the marks in a name of a key that is a list or a mapping': (_, expected, got) =>
    expected && got && [expected, got].some((it) => keys(it).some(isWritten)) && same(unmarked(expected), unmarked(got)),
  'a key with its `:` in the next line': isLess(/\n[ \t]+:(\s|$)/),
  'a `:` further in than its `?`, which has nothing': (text, expected, got) => expected && got && /\?[ \t]*\r?\n\s+:(\s|$)/.test(text),
  // It is a part of the key here, so that can also be there twice or not.
  'a byte order mark after blank lines and comments': (text) => /^([ \t]*(#.*)?\r?\n)+\uFEFF/.test(text),
  'a mapping with an alias for itself as a key': isLess(/&(\S+)\s[^]*\*\1/),
  'an empty key after the brackets or quotes of a value': (_, expected, got) => expected && !got && keys(expected).includes(''),
  'what is wrong after a key with a `?`': isLess(/^[ -]*\?[ \t\r]*(\s|$)/m),
  'an escaped quote for the last one of a line': isLess(/(\\"|\'\')[ \t]*\r?$/m),
  'a tab after an anchor or a tag': isLess(/[&!]\S*\t/),
  'a tab before an anchor or a tag, or a lone CR after it': isMore(/\t[&!]|[&!]\S*\r(?!\n)/),
  'a blank line or a comment before a key in brackets': isMore(/^[ \t]*(#.*)?\r?\n[ \t-]*[[{]/m),
  'a line with only a tab': isMore(/^[ \t]*\t[ \t]*\r?$/m),
  'a comment after a lone CR': isMore(/\r(?!\n)[ \t]*#/),
  'a `%` in a tag that is no code': isMore(/!\S*%(?![\da-f]{2})/i),
  'an anchor or a tag next to brackets or quotes': isMore(/[&!][^\s[\]{},]*[[{"\']/),
  'a `?` alone in brackets': isMore(/[[{,]\s*\?\s/),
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
const fences = /^\ufeff*---[ \t]*\r?\n([^]*?)(?:(?<=\n)|\r?\n)---[ \t]*(?:\r?\n|$)/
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
  't: |2', 'a: "x', '  y"', 'k: "b\\nc"', 'k: "\\"b\\" \\\\"', 'title: {{title}}', '[b]: 1', '{{b}}: 1', '? [b]', '\ufeffb: 1', '{a: 1, b: ![true]}', '- "[[A]]"', '  - "[[A]]"', '  - "[A](b.md)"', '  - \'[[A|b]]\'', "a: 'it''s'", '<<: {b: 1}', 'a: *x', 'b: &x {c: 1}', '&x k: 1', '&x', '!x', 'a: "x\\', 'n: 010', 'n: 0x1F',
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
