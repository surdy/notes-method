// What is slow in the reference parser, or stops it, and rules of it that surprise. The times
// and the trees are quoted in plans/ofm-parser-design.md. Run it with `../run.sh reference-slow`.
import remark from 'remark-parse'
import unified from 'unified'

const parse = (text) => unified().use(remark, { commonmark: true }).parse(text)

function time(text) {
  let best = Infinity
  for (let run = 0; run < 2; run++) {
    const start = performance.now()
    try {
      parse(text)
    } catch (error) {
      return error.message
    }
    best = Math.min(best, performance.now() - start)
  }
  return `${best.toFixed(0)} ms`
}

function show(node) {
  if (node.children) return `${node.type}(${node.children.map(show).join(' ')})`
  return node.value === undefined ? node.type : `${node.type} ${JSON.stringify(node.value)}`
}

parse('a *b* `c`\n\n- d\n'.repeat(500)) // Let the engine warm up.

const patterns = [
  ['_a', [500, 1000, 2000], (n) => '_a '.repeat(n)],
  ['![a', [2000, 4000, 8000], (n) => '![a '.repeat(n)],
  ['<a@', [2000, 4000, 8000], (n) => '<a@'.repeat(n)],
  ['lazy lines in an item', [4000, 8000, 16000], (n) => '- a\n' + 'b\n'.repeat(n)],
  ['lazy lines in a quote', [2000, 4000, 8000], (n) => '> a\n' + 'b\n'.repeat(n)],
  ['lazy lines in 50 quotes', [2000, 4000, 8000], (n) => '>'.repeat(50) + ' a\n' + 'b\n'.repeat(n)],
  ['@', [1000, 5000, 10000], (n) => '@ '.repeat(n)],
  ['nested quotes', [1000, 2000, 5000], (n) => '>'.repeat(n) + 'a'],
]
for (const [name, sizes, make] of patterns) {
  const times = sizes.map((n) => `${make(n).length} B: ${time(make(n))}`)
  console.log(`${name.padEnd(24)} ${times.join('   ')}`)
}

for (const text of [
  'a <a href="x"> b\n\n- [c](d)\n\n</a>\n\n[c](d)',
  'www.a.bc/\\* foo*',
  '``foo`',
  '~~a\\~~b',
  '&copy 1',
  '[a\n\nb]: c',
  '>a\n    b',
  'a\n    b',
]) {
  console.log(`${JSON.stringify(text)}\n    ${show(parse(text))}`)
}
